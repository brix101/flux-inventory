//! Sprint 16 slice 1, attachments core, the tester's edges: every check on the `attachments` table
//! (name length, status, removal and deletion order, unique folders, restrict and null-on-delete
//! keys), `Target::can_attach` for each default group, deny overrides, archived and hidden records,
//! every PO state and other companies, the optimizer's read limit at both ends, attachment entries
//! in the Audit log, and the attachment routes: another company's ids, guests, the throttle and the
//! upload body limit.

use crate::support::{
    TwoCompanies, attach, customer, customer_and_supplier, join, jpeg, override_access, po_line, product,
    purchase_order, put_in_groups, set_po_state, supplier, two_companies,
};
use app::access::{self, Permission};
use app::models::{Attachment, AttachmentKind, Company, CompanyPartner, Note, NoteKind, PoState, User};
use app::records::{RecordType, Target};
use app::{attachments, audit, images};
use image::ImageFormat;
use laravel::db::{self, Json};
use laravel::http::client::Attachment as Upload;
use laravel::model::{create, update};
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn unique_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_unique_violation(&error))
}

/// A note written straight to the table (notes may be inserted, never changed).
async fn note_in(company: &Company, record_type: RecordType, record_id: i64, author: &User) -> laravel::Result<Note> {
    create!(Note {
        company_id: company.id,
        record_type: record_type,
        record_id: record_id,
        kind: NoteKind::Note,
        body: "See the file.",
        mentions: Json(Vec::new()),
        user_id: author.id,
        user_name: &author.name,
        created_at: laravel::now().timestamp(),
    })
    .await
}

/// A new member of `company` with no groups and exactly these permissions, as overrides.
async fn with_overrides(company: &Company, email: &str, permissions: &[(Permission, bool)]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Pat Person", email: email }).await?;
    join(company, &user).await?;
    override_access(company, &user, permissions).await?;
    Ok(user)
}

/// A new member of `company` in these default groups, then these overrides.
async fn grouped(
    company: &Company,
    email: &str,
    groups: &[&str],
    overrides: &[(Permission, bool)],
) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Gus Grouped", email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    if !overrides.is_empty() {
        override_access(company, &user, overrides).await?;
    }
    Ok(user)
}

async fn super_admin(email: &str) -> laravel::Result<User> {
    create!(User::factory() { name: "Sam Super", email: email, is_super_admin: true }).await
}

// --- The table ----------------------------------------------------------------------------------

#[laravel::test]
async fn every_allowed_type_is_stored_and_every_other_combination_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    for (kind, content_type, extension) in Attachment::TYPES {
        let row = create!(Attachment::factory() {
            company: &s.alpha,
            kind: kind,
            content_type: content_type,
            extension: extension,
        })
        .await?;
        assert_eq!(row.content_type, content_type);
    }

    let refused = [
        (AttachmentKind::Image, "application/pdf", "pdf"),
        (AttachmentKind::Pdf, "application/pdf", "jpg"),
        (AttachmentKind::Image, "image/png", "jpg"),
        (AttachmentKind::Image, "image/jpeg", "jpeg"),
        (AttachmentKind::Image, "image/jpeg", "JPG"),
        (AttachmentKind::Image, "IMAGE/JPEG", "jpg"),
        (AttachmentKind::Image, "image/gif", "gif"),
        (AttachmentKind::Image, "text/html", "html"),
        (AttachmentKind::Pdf, "application/octet-stream", "exe"),
    ];
    for (kind, content_type, extension) in refused {
        let row = create!(Attachment::factory() {
            company: &s.alpha,
            kind: kind,
            content_type: content_type,
            extension: extension,
        })
        .await;
        assert!(check_violation(row), "{kind:?} {content_type} .{extension} is refused");
    }

    // Columns the model can't misspell, written raw.
    let row = create!(Attachment::factory() { company: &s.alpha }).await?;
    let id = row.id;
    let video = db::query!("update attachments set kind = 'video' where id = {id}")
        .statement()
        .await;
    assert!(check_violation(video), "an unknown kind");
    let stuck = db::query!("update attachments set status = 'queued' where id = {id}")
        .statement()
        .await;
    assert!(check_violation(stuck), "an unknown status");
    for status in ["processing", "ready", "failed"] {
        db::query!("update attachments set status = {status} where id = {id}")
            .statement()
            .await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_name_holds_at_most_200_characters_and_is_never_blank(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    // Characters, not bytes: 200 two-byte letters fit.
    let accented = "é".repeat(Attachment::MAX_NAME_CHARS);
    let longest = create!(Attachment::factory() { company: &s.alpha, original_name: &accented }).await?;
    assert_eq!(longest.original_name.chars().count(), 200);

    let too_long = "a".repeat(Attachment::MAX_NAME_CHARS + 1);
    let refused = create!(Attachment::factory() { company: &s.alpha, original_name: &too_long }).await;
    assert!(refused.is_err(), "201 characters are refused, never cut silently");

    for blank in ["", " ", "     "] {
        let row = create!(Attachment::factory() { company: &s.alpha, original_name: blank }).await;
        assert!(check_violation(row), "{blank:?} is refused");
    }
    Ok(())
}

#[laravel::test]
async fn a_size_is_positive_and_a_folder_is_used_once(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    for size in [0, -1, i64::MIN] {
        let row = create!(Attachment::factory() { company: &s.alpha, size: size }).await;
        assert!(check_violation(row), "a size of {size} is refused");
    }
    let one = create!(Attachment::factory() { company: &s.alpha, size: 1 }).await?;
    // 10 GB still fits the column: the 10 MB cap is the upload's, not the table's.
    create!(Attachment::factory() { company: &s.alpha, size: 10_000_000_000_i64 }).await?;

    // Two rows sharing one folder would delete each other's files.
    let twin = create!(Attachment::factory() { company: &s.beta, folder: one.folder }).await;
    assert!(
        unique_violation(twin),
        "a folder belongs to one attachment, across companies too"
    );
    Ok(())
}

#[laravel::test]
async fn removal_and_deletion_go_in_order(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let user = &s.alpha_user;
    let now = laravel::now().timestamp();

    let remover_without_time = create!(Attachment::factory() { company: &s.alpha, removed_by: user.id }).await;
    assert!(check_violation(remover_without_time), "removed_by needs removed_at");

    let deleter_without_time = create!(Attachment::factory() {
        company: &s.alpha,
        removed_by: user.id,
        removed_at: now,
        deleted_by: user.id,
    })
    .await;
    assert!(check_violation(deleter_without_time), "deleted_by needs deleted_at");

    let deleted_without_removal = create!(Attachment::factory() { company: &s.alpha, deleted_at: now }).await;
    assert!(
        check_violation(deleted_without_removal),
        "deleted_at alone, without a removal, is refused"
    );

    // A removed attachment whose remover's account is gone keeps its time.
    let orphan = create!(Attachment::factory() { company: &s.alpha, removed_at: now }).await?;
    assert!(orphan.is_removed() && !orphan.is_deleted());

    // Taking the removal back from a deleted file is refused too.
    let gone = create!(Attachment::factory() {
        company: &s.alpha,
        removed_by: user.id,
        removed_at: now,
        deleted_by: user.id,
        deleted_at: now,
    })
    .await?;
    let id = gone.id;
    let undone = db::query!("update attachments set removed_at = null, removed_by = null where id = {id}")
        .statement()
        .await;
    assert!(check_violation(undone), "a deleted file stays removed");
    Ok(())
}

#[laravel::test]
async fn a_gone_account_leaves_its_attachments_with_no_name(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let leaver = create!(User::factory() { name: "Lee Leaver", email: "lee@attach.test" }).await?;
    let now = laravel::now().timestamp();
    let row = create!(Attachment::factory() {
        company: &s.alpha,
        uploaded_by: leaver.id,
        removed_by: leaver.id,
        removed_at: now,
        deleted_by: leaver.id,
        deleted_at: now,
    })
    .await?;

    let leaver_id = leaver.id;
    db::query!("delete from users where id = {leaver_id}")
        .statement()
        .await?;

    let row = Attachment::find(row.id).await?.expect("the row stays");
    assert_eq!((row.uploaded_by, row.removed_by, row.deleted_by), (None, None, None));
    assert!(
        row.is_removed() && row.is_deleted(),
        "the times stay, so the checks still hold"
    );
    Ok(())
}

#[laravel::test]
async fn a_company_with_attachments_is_never_deleted(_app: Application) -> laravel::Result<()> {
    // Bare companies: nothing else refers to them.
    let kept = create!(Company::factory() { name: "Kept", code: "kept" }).await?;
    let spare = create!(Company::factory() { name: "Spare", code: "spare" }).await?;
    create!(Attachment::factory() { company: &kept }).await?;

    let (kept_id, spare_id) = (kept.id, spare.id);
    db::query!("delete from companies where id = {spare_id}")
        .statement()
        .await?;
    let refused = db::query!("delete from companies where id = {kept_id}")
        .statement()
        .await;
    let error = refused.expect_err("an attachment keeps its company");
    assert!(
        format!("{error:#}").contains("attachments"),
        "refused by the attachments key: {error:#}"
    );
    assert!(Company::find(kept_id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn an_attachment_keeps_to_its_notes_company_both_ways(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let alpha_note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;

    // Beta's row naming Alpha's note.
    let crossed = create!(Attachment::factory() {
        company: &s.beta,
        record_id: bolt.id,
        note_id: alpha_note.id,
    })
    .await;
    assert!(
        crossed.is_err_and(|error| db::is_foreign_key_violation(&error)),
        "Beta's attachment can't hang off Alpha's note"
    );

    // A note id that doesn't exist at all.
    let dangling = create!(Attachment::factory() { company: &s.alpha, note_id: alpha_note.id + 1_000 }).await;
    assert!(dangling.is_err_and(|error| db::is_foreign_key_violation(&error)));

    // The same note in its own company takes several files.
    attach(&alpha_note, "front.jpg", &jpeg(20, 20)).await?;
    attach(&alpha_note, "back.jpg", &jpeg(20, 20)).await?;
    Ok(())
}

// --- Who may attach: default groups -------------------------------------------------------------

#[laravel::test]
async fn the_default_groups_attach_where_they_edit(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = Target::Product(product(&s.beta, "Hex bolt M8", "HB-M8").await?);
    let buyer = Target::Partner(customer(&s.alpha, "Northwind Retail").await?);
    let vendor = Target::Partner(supplier(&s.alpha, "Acme Supply").await?);
    let both = Target::Partner(customer_and_supplier(&s.alpha, "Acme Trading").await?);
    let acme = supplier(&s.alpha, "Acme Parts").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let order =
        Target::PurchaseOrder(purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&nut, "1", "2")]).await?);

    // (groups, product, customer, supplier, both, PO)
    let cases: [(&[&str], [bool; 5]); 8] = [
        // Carl's Inventory User: views products and POs, edits neither.
        (&["inventory_user"], [false, false, false, false, false]),
        (&["inventory_manager"], [true, false, false, false, false]),
        (&["purchase_user"], [false, false, true, true, true]),
        (&["purchase_manager"], [false, false, true, true, true]),
        (&["sales_own"], [false, true, false, true, false]),
        (&["sales_manager"], [false, true, false, true, false]),
        (&[access::ADMINISTRATOR], [false, false, false, false, false]),
        (&["sales_all", "inventory_user"], [false, true, false, true, false]),
    ];
    for (index, (groups, expected)) in cases.into_iter().enumerate() {
        let user = grouped(&s.alpha, &format!("g{index}@attach.test"), groups, &[]).await?;
        let mut got = [false; 5];
        for (slot, target) in [&bolt, &buyer, &vendor, &both, &order].into_iter().enumerate() {
            got[slot] = target.can_attach(&user, &s.alpha).await?;
        }
        assert_eq!(got, expected, "{groups:?}: product, customer, supplier, both, PO");
    }
    Ok(())
}

#[laravel::test]
async fn a_deny_override_takes_attaching_away(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = Target::Product(product(&s.alpha, "Hex bolt M8", "HB-M8").await?);
    let buyer = Target::Partner(customer(&s.alpha, "Northwind Retail").await?);
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let order =
        Target::PurchaseOrder(purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&nut, "1", "2")]).await?);
    let vendor = Target::Partner(acme);

    let no_product_edit = grouped(
        &s.alpha,
        "d1@attach.test",
        &["inventory_manager"],
        &[(Permission::ProductsEdit, false)],
    )
    .await?;
    assert!(!bolt.can_attach(&no_product_edit, &s.alpha).await?);

    let no_product_view = grouped(
        &s.alpha,
        "d2@attach.test",
        &["inventory_manager"],
        &[(Permission::ProductsView, false)],
    )
    .await?;
    assert!(
        !bolt.can_attach(&no_product_view, &s.alpha).await?,
        "edit but can't view"
    );

    let no_customer_edit = grouped(
        &s.alpha,
        "d3@attach.test",
        &["sales_manager"],
        &[(Permission::CustomersEdit, false)],
    )
    .await?;
    assert!(!buyer.can_attach(&no_customer_edit, &s.alpha).await?);
    // Partners edit (shared details) isn't a role's edit permission.
    assert!(
        access::allows(&no_customer_edit, &s.alpha, Permission::PartnersEdit).await?,
        "still edits contact details"
    );

    let no_supplier_view = grouped(
        &s.alpha,
        "d4@attach.test",
        &["purchase_user"],
        &[(Permission::SuppliersView, false)],
    )
    .await?;
    assert!(!vendor.can_attach(&no_supplier_view, &s.alpha).await?);

    let no_po_edit = grouped(
        &s.alpha,
        "d5@attach.test",
        &["purchase_manager"],
        &[(Permission::PurchaseOrdersEdit, false)],
    )
    .await?;
    assert!(!order.can_attach(&no_po_edit, &s.alpha).await?);
    assert_eq!(
        order
            .ensure_can_attach(&no_po_edit, &s.alpha)
            .await
            .unwrap_err()
            .status(),
        403
    );

    let no_po_view = grouped(
        &s.alpha,
        "d6@attach.test",
        &["purchase_user"],
        &[(Permission::PurchaseOrdersView, false)],
    )
    .await?;
    assert!(!order.can_attach(&no_po_view, &s.alpha).await?);

    // An override can also give it to someone in no group.
    let given = with_overrides(
        &s.alpha,
        "d7@attach.test",
        &[
            (Permission::PurchaseOrdersView, true),
            (Permission::PurchaseOrdersEdit, true),
        ],
    )
    .await?;
    assert!(order.can_attach(&given, &s.alpha).await?);
    Ok(())
}

// --- Who may attach: records and companies ------------------------------------------------------

#[laravel::test]
async fn a_po_takes_files_in_every_state(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let editor = grouped(&s.alpha, "buyer@attach.test", &["purchase_user"], &[]).await?;
    let reader = grouped(&s.alpha, "reader@attach.test", &["inventory_user"], &[]).await?;

    for state in PoState::ALL {
        let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "4", "3")]).await?;
        let order = Target::PurchaseOrder(set_po_state(&order, state).await?);
        assert!(order.can_attach(&editor, &s.alpha).await?, "{state:?}");
        assert!(!order.can_attach(&reader, &s.alpha).await?, "{state:?}: view only");
    }
    Ok(())
}

#[laravel::test]
async fn archived_and_hidden_records_still_take_files_from_their_editors(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let mut buyer = customer(&s.alpha, "Northwind Retail").await?;
    let hidden = customer(&s.beta, "Southwind Retail").await?;
    audit::transaction(async || {
        update!(bolt { active: false }).await?;
        update!(buyer { active: false }).await?;
        create!(CompanyPartner {
            company_id: s.alpha.id,
            partner_id: hidden.id,
            active: false,
        })
        .await?;
        Ok(())
    })
    .await?;

    let stock_keeper = grouped(&s.alpha, "keeper@attach.test", &["inventory_manager"], &[]).await?;
    let seller = grouped(&s.alpha, "seller@attach.test", &["sales_own"], &[]).await?;
    let looker = grouped(&s.alpha, "looker@attach.test", &["inventory_user"], &[]).await?;

    let (bolt, buyer, hidden) = (Target::Product(bolt), Target::Partner(buyer), Target::Partner(hidden));
    assert!(bolt.can_attach(&stock_keeper, &s.alpha).await?, "an archived product");
    assert!(buyer.can_attach(&seller, &s.alpha).await?, "an archived contact");
    assert!(hidden.can_attach(&seller, &s.alpha).await?, "a contact hidden here");
    assert!(!bolt.can_attach(&looker, &s.alpha).await?);
    Ok(())
}

#[laravel::test]
async fn permissions_in_one_company_never_attach_in_another(_app: Application) -> laravel::Result<()> {
    let TwoCompanies { alpha, beta, .. } = two_companies().await?;
    let bolt = Target::Product(product(&alpha, "Hex bolt M8", "HB-M8").await?);
    let buyer = Target::Partner(customer(&alpha, "Northwind Retail").await?);
    let acme = supplier(&beta, "Acme Supply").await?;
    let nut = product(&beta, "Hex nut M8", "HN-M8").await?;
    let ben = grouped(
        &beta,
        "ben@attach.test",
        &["inventory_manager", "sales_manager", "purchase_manager"],
        &[],
    )
    .await?;
    let beta_order = Target::PurchaseOrder(purchase_order(&beta, &acme, &ben, vec![po_line(&nut, "1", "2")]).await?);

    // Beta's manager, not a member of Alpha: nothing there, even on shared records.
    assert!(!bolt.can_attach(&ben, &alpha).await?);
    assert!(!buyer.can_attach(&ben, &alpha).await?);
    assert!(
        bolt.can_attach(&ben, &beta).await?,
        "the same shared product, from Beta"
    );

    // Alpha's PO manager with Beta's PO through Alpha: 404, never 403.
    let ana = grouped(&alpha, "ana@attach.test", &["purchase_manager"], &[]).await?;
    assert!(!beta_order.can_attach(&ana, &alpha).await?);
    assert_eq!(
        beta_order.ensure_can_attach(&ana, &alpha).await.unwrap_err().status(),
        404
    );

    // A super admin follows the PO's company too.
    let root = super_admin("root@attach.test").await?;
    assert_eq!(
        beta_order.ensure_can_attach(&root, &alpha).await.unwrap_err().status(),
        404
    );
    beta_order.ensure_can_attach(&root, &beta).await?;
    assert!(
        bolt.can_attach(&root, &beta).await?,
        "a shared product from any company"
    );
    Ok(())
}

// --- The optimizer's read limit -----------------------------------------------------------------

/// A small JPEG padded with zeros after its end marker to exactly `len` bytes: decoders stop at the
/// end marker, so only the read limit sees the size.
fn padded_jpeg(len: usize) -> Vec<u8> {
    let mut bytes = jpeg(640, 480);
    assert!(bytes.len() < len);
    bytes.resize(len, 0);
    bytes
}

#[laravel::test]
async fn the_optimizer_reads_a_10_mib_upload_and_refuses_one_over_11_mib(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;

    storage::put(
        "uploads/max/original.jpg",
        padded_jpeg(attachments::MAX_FILE_BYTES as usize),
    )
    .await?;
    images::optimize("uploads/max/original.jpg", "uploads/max", &[Attachment::PREVIEW_SIZE]).await?;
    let preview = storage::get("uploads/max/256.webp").await?;
    let preview = image::load_from_memory_with_format(&preview, ImageFormat::WebP).expect("a WebP");
    assert_eq!((preview.width(), preview.height()), (256, 192));

    storage::put("uploads/nine/original.jpg", padded_jpeg(9_000_000)).await?;
    images::optimize("uploads/nine/original.jpg", "uploads/nine", &[Attachment::PREVIEW_SIZE]).await?;
    disk.assert_exists("uploads/nine/256.webp").await;

    let over = images::MAX_SOURCE_BYTES as usize + 1;
    storage::put("uploads/huge/original.jpg", padded_jpeg(over)).await?;
    let refused = images::optimize("uploads/huge/original.jpg", "uploads/huge", &[Attachment::PREVIEW_SIZE]).await;
    assert!(refused.is_err(), "a stored file over 11 MiB is never read whole");
    disk.assert_missing("uploads/huge/256.webp").await;
    Ok(())
}

// --- History ------------------------------------------------------------------------------------

/// Writes `event` for the attachment as Remove and Delete for good will.
async fn log(file: &Attachment, event: &str) -> laravel::Result<()> {
    let name = file.original_name.clone();
    let record = file.audit_record_on(&attachments::target(file).await?);
    audit::transaction(async || audit::change(record.clone(), event, "Attachment", Some(name.clone()), None).await)
        .await
}

async fn audit_rows(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("entries")
}

fn attachment_labels(rows: &[Value]) -> Vec<String> {
    let mut labels: Vec<String> = rows
        .iter()
        .filter(|row| row["recordType"] == "attachment")
        .map(|row| row["recordLabel"].as_str().unwrap_or_default().to_owned())
        .collect();
    labels.sort();
    labels
}

#[laravel::test]
async fn attachment_entries_follow_the_audit_logs_subject_rules_and_stay_in_their_company(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Owned by Beta, so a shared product's entry would normally also list in Beta.
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let buyer = customer(&s.alpha, "Northwind Retail").await?;
    let vendor = supplier(&s.beta, "Acme Supply").await?;
    let order = purchase_order(&s.alpha, &vendor, &s.alpha_user, vec![po_line(&bolt, "1", "2")]).await?;

    for (record_type, id, name) in [
        (RecordType::Product, bolt.id, "product.jpg"),
        (RecordType::Partner, buyer.id, "customer.jpg"),
        (RecordType::Partner, vendor.id, "supplier.jpg"),
        (RecordType::PurchaseOrder, order.id, "order.pdf"),
    ] {
        let note = note_in(&s.alpha, record_type, id, &s.alpha_user).await?;
        let file = attach(&note, name, &jpeg(10, 10)).await?;
        log(&file, "attachment.removed").await?;
    }

    let everything = grouped(
        &s.alpha,
        "all@attach.test",
        &["sales_manager", "purchase_manager", access::ADMINISTRATOR],
        &[],
    )
    .await?;
    let rows = audit_rows(&app, &everything, "/alpha/settings/audit").await;
    let on_order = format!("order.pdf on {}", order.number);
    assert_eq!(
        attachment_labels(&rows),
        [
            "customer.jpg on Northwind Retail",
            on_order.as_str(),
            "product.jpg on Hex bolt M8",
            "supplier.jpg on Acme Supply"
        ]
    );
    let removed = rows
        .iter()
        .find(|row| row["recordLabel"] == on_order.as_str())
        .expect("the PO's");
    assert_eq!(removed["event"], "attachment.removed");

    // Sees customers only, and no POs.
    let sales = with_overrides(
        &s.alpha,
        "sales@attach.test",
        &[
            (Permission::AuditView, true),
            (Permission::ProductsView, true),
            (Permission::CustomersView, true),
        ],
    )
    .await?;
    let rows = audit_rows(&app, &sales, "/alpha/settings/audit").await;
    assert_eq!(
        attachment_labels(&rows),
        ["customer.jpg on Northwind Retail", "product.jpg on Hex bolt M8"]
    );

    // Beta owns the product and the supplier: none of Alpha's files list there.
    let beta_admin = grouped(
        &s.beta,
        "beta@attach.test",
        &["sales_manager", "purchase_manager", access::ADMINISTRATOR],
        &[],
    )
    .await?;
    let rows = audit_rows(&app, &beta_admin, "/beta/settings/audit").await;
    assert!(attachment_labels(&rows).is_empty(), "{rows:?}");
    Ok(())
}

// --- Routes -------------------------------------------------------------------------------------

const VERSIONS: [&str; 3] = ["preview", "view", "original"];

/// Every attachment route for this id through `code`, as (method, url).
fn routes(code: &str, id: i64) -> Vec<(&'static str, String)> {
    let base = format!("/{code}/attachments/{id}");
    let mut routes: Vec<_> = VERSIONS.iter().map(|v| ("GET", format!("{base}/{v}"))).collect();
    routes.push(("POST", format!("{base}/removal")));
    routes.push(("DELETE", format!("{base}/file")));
    routes
}

async fn status_of(app: &Application, user: Option<&User>, method: &str, url: &str) -> u16 {
    let request = match method {
        "GET" => app.get(url),
        "POST" => app.post(url).json(json!({})),
        _ => app.delete(url),
    };
    let request = match user {
        Some(user) => request.acting_as(user),
        None => request,
    };
    request.await.status().as_u16()
}

#[laravel::test]
async fn another_companys_attachment_is_404_on_every_route(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;
    let photo = attach(&note, "shelf.jpg", &jpeg(40, 30)).await?;

    // Beta's managers and a super admin, through Beta's URL with Alpha's id.
    let ben = grouped(
        &s.beta,
        "ben@attach.test",
        &["inventory_manager", access::ADMINISTRATOR],
        &[],
    )
    .await?;
    let root = super_admin("root@attach.test").await?;
    for user in [&ben, &root] {
        for (method, url) in routes("beta", photo.id) {
            assert_eq!(status_of(&app, Some(user), method, &url).await, 404, "{method} {url}");
        }
    }

    // Beta's manager through Alpha's URL: not a member there.
    for (method, url) in routes("alpha", photo.id) {
        let status = status_of(&app, Some(&ben), method, &url).await;
        assert!(status == 403 || status == 404, "{method} {url}: {status}");
    }

    // Ids that don't exist, and an unknown version.
    for (method, url) in routes("alpha", photo.id + 1_000) {
        assert_eq!(status_of(&app, Some(&root), method, &url).await, 404, "{method} {url}");
    }
    let alpha_admin = grouped(
        &s.alpha,
        "ana@attach.test",
        &["inventory_manager", access::ADMINISTRATOR],
        &[],
    )
    .await?;
    for version in ["thumbnail", "256", "..", "original.jpg"] {
        let url = format!("/alpha/attachments/{}/{version}", photo.id);
        assert_eq!(status_of(&app, Some(&alpha_admin), "GET", &url).await, 404, "{url}");
    }
    Ok(())
}

#[laravel::test]
async fn guests_never_reach_an_attachment(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = note_in(&s.alpha, RecordType::Product, bolt.id, &s.alpha_user).await?;
    let photo = attach(&note, "shelf.jpg", &jpeg(40, 30)).await?;

    let mut all = routes("alpha", photo.id);
    all.push(("POST", "/alpha/attachments".to_owned()));
    for (method, url) in all {
        let status = status_of(&app, None, method, &url).await;
        assert!(
            [302, 303, 401, 419].contains(&status),
            "{method} {url}: a guest gets {status}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn the_eleventh_upload_in_a_minute_is_refused_per_user(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let ana = grouped(&s.alpha, "ana@attach.test", &["inventory_manager"], &[]).await?;
    let dana = grouped(&s.alpha, "dana@attach.test", &["inventory_manager"], &[]).await?;
    let post = |user: &User| {
        app.post("/alpha/attachments")
            .acting_as(user)
            .json(json!({ "type": "product", "id": bolt.id, "body": "Look" }))
    };

    app.freeze_time();
    for attempt in 1..=10 {
        let status = post(&ana).await.status().as_u16();
        assert_ne!(status, 429, "attempt {attempt}");
    }
    post(&ana).await.assert_status(429);
    let other = post(&dana).await.status().as_u16();
    assert_ne!(other, 429, "another user has their own ten");
    Ok(())
}

#[laravel::test]
async fn an_upload_form_may_be_far_bigger_than_the_default_16_mb(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let ana = grouped(&s.alpha, "ana@attach.test", &["inventory_manager"], &[]).await?;
    let form = [
        ("type", "product".to_owned()),
        ("id", bolt.id.to_string()),
        ("body", "Scans".to_owned()),
    ];

    // The notes route keeps the default: 20 MB is too much there.
    let notes = app
        .post("/alpha/notes")
        .acting_as(&ana)
        .form(form.clone())
        .attach("files[]", Upload::fake("scan.pdf", 20_000))
        .await;
    assert_eq!(notes.status().as_u16(), 413, "the default limit applies elsewhere");

    let roomy = app
        .post("/alpha/attachments")
        .acting_as(&ana)
        .form(form.clone())
        .attach("files[]", Upload::fake("scan.pdf", 20_000))
        .await;
    assert_ne!(roomy.status().as_u16(), 413, "20 MB passes the route's own limit");

    let huge = app
        .post("/alpha/attachments")
        .acting_as(&ana)
        .form(form)
        .attach("files[]", Upload::fake("scan.pdf", 110_000))
        .await;
    assert_eq!(huge.status().as_u16(), 413, "past 105 MB the form is refused unread");
    Ok(())
}

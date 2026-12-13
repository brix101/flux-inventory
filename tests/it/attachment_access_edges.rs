//! Sprint 16 slice 3, tester's edges: Delete for good while the image job waits, two removals at
//! once, the removal throttle, POs and contacts following their own permissions, a super admin
//! who lost the role mid-request, and removed files never leaking through notes, notifications,
//! History or the Audit log.

use crate::support::{
    customer, entries, jpeg, manager_of, member_in, override_access, page_history, page_notes, pdf, po_line, product,
    purchase_order, supplier, two_companies,
};
use app::access::Permission;
use app::attachments;
use app::jobs::OptimizeAttachmentImage;
use app::models::{Attachment, AttachmentStatus, AuditLog, User};
use laravel::http::client::Attachment as File;
use laravel::model::{create, update};
use laravel::queue;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const VERSIONS: [&str; 3] = ["preview", "view", "original"];

async fn super_admin(email: &str) -> laravel::Result<User> {
    create!(User::factory() { name: "Sam Super", email: email, is_super_admin: true }).await
}

async fn upload_to(
    app: &Application,
    user: &User,
    record_type: &str,
    record_id: i64,
    body: &str,
    files: Vec<File>,
) -> TestResponse {
    let mut request = app
        .post("/alpha/attachments")
        .acting_as(user)
        .header("accept", "application/json")
        .form([
            ("record_type", record_type.to_owned()),
            ("record_id", record_id.to_string()),
            ("body", body.to_owned()),
        ]);
    for file in files {
        request = request.attach("files[]", file);
    }
    request.await
}

async fn remove_as(app: &Application, user: &User, attachment: &Attachment) -> TestResponse {
    app.post(format!("/alpha/attachments/{}/removal", attachment.id))
        .acting_as(user)
        .json(json!({}))
        .await
}

async fn delete_as(app: &Application, user: &User, attachment: &Attachment) -> TestResponse {
    app.delete(format!("/alpha/attachments/{}/file", attachment.id))
        .acting_as(user)
        .header("accept", "application/json")
        .await
}

async fn open(app: &Application, user: &User, attachment: &Attachment, version: &str) -> u16 {
    app.get(format!("/alpha/attachments/{}/{version}", attachment.id))
        .acting_as(user)
        .await
        .status()
        .as_u16()
}

async fn latest() -> laravel::Result<Attachment> {
    Attachment::query()
        .order_by(Attachment::id.desc())
        .first_or_fail()
        .await
}

async fn reload(attachment: &Attachment) -> Attachment {
    Attachment::find(attachment.id).await.unwrap().expect("the row stays")
}

async fn stored_files() -> laravel::Result<Vec<String>> {
    let mut files: Vec<String> = storage::all_files("companies")?.try_collect().await?;
    files.sort_unstable();
    Ok(files)
}

fn count(rows: &[AuditLog], event: &str) -> usize {
    rows.iter().filter(|row| row.event == event).count()
}

// --- Delete for good ----------------------------------------------------------------------------

/// Upload, Remove and Delete for good while the image's job still waits in the queue: the folder
/// goes, and the job running afterwards writes nothing back and leaves the row as it was.
#[laravel::test]
async fn delete_for_good_while_the_job_is_pending_leaves_no_files(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@access-edges.test").await?;
    let root = super_admin("root@access-edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload_to(
        &app,
        &ana,
        "product",
        bolt.id,
        "",
        vec![File::from_data(jpeg(800, 600), "shelf.jpg")],
    )
    .await
    .assert_redirect();
    queue.assert_pushed_times::<OptimizeAttachmentImage>(1);
    let photo = latest().await?;
    assert_eq!(photo.status, AttachmentStatus::Processing);

    // Not removed yet: Delete for good is refused.
    delete_as(&app, &root, &photo).await.assert_invalid(&["attachment"]);
    remove_as(&app, &ana, &photo).await.assert_redirect();
    delete_as(&app, &root, &photo).await.assert_redirect();
    disk.assert_missing(&photo.original_path()).await;
    assert!(stored_files().await?.is_empty());

    app.job(OptimizeAttachmentImage {
        attachment_id: photo.id,
    })
    .await
    .assert_succeeded();
    assert!(stored_files().await?.is_empty(), "the job wrote nothing back");
    let after = reload(&photo).await;
    assert!(after.is_deleted());
    assert_eq!(after.status, AttachmentStatus::Processing);

    // Its failure hook arriving late doesn't touch it either way that matters to anyone.
    OptimizeAttachmentImage {
        attachment_id: photo.id,
    }
    .mark_failed()
    .await?;
    for version in VERSIONS {
        assert_eq!(open(&app, &root, &photo, version).await, 404);
    }

    // The note still lists it, removed and deleted.
    let notes = page_notes(&app, &ana, format!("/alpha/products/{}", bolt.id)).await;
    let entry = &notes[0]["attachments"][0];
    assert_eq!(entry["name"], "shelf.jpg");
    assert_eq!(entry["deleted"], true);
    assert_eq!(entry["removed"]["byName"], "Ana Reyes");
    Ok(())
}

/// A super admin whose role was taken away after the request loaded them is refused under the
/// lock, and nothing is deleted.
#[laravel::test]
async fn delete_for_good_rechecks_the_super_admin_role(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@access-edges.test").await?;
    let root = super_admin("root@access-edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = app::notes::post(
        &ana,
        &s.alpha,
        &app::records::Target::Product(bolt.clone()),
        "Note",
        &[],
    )
    .await?;
    let photo = crate::support::attach(&note, "shelf.jpg", &jpeg(40, 30)).await?;
    crate::support::put_original(&photo, &jpeg(40, 30)).await?;
    attachments::remove(&ana, &s.alpha, &photo).await?;

    let mut demoted = User::find_or_fail(root.id).await?;
    app::audit::transaction(async || {
        update!(demoted { is_super_admin: false }).await?;
        Ok(())
    })
    .await?;
    let refused = attachments::delete_files(&root, &s.alpha, &photo).await;
    assert_eq!(refused.unwrap_err().status().as_u16(), 403);
    assert!(!reload(&photo).await.is_deleted());
    disk.assert_exists(&photo.original_path()).await;
    assert_eq!(count(&entries("attachment", photo.id).await?, "attachment.deleted"), 0);
    Ok(())
}

// --- Remove -------------------------------------------------------------------------------------

/// Two removals at the same moment: both answer, the file is removed once, and one entry is written.
#[laravel::test]
async fn removing_twice_at_once_writes_one_entry(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@access-edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload_to(
        &app,
        &ana,
        "product",
        bolt.id,
        "",
        vec![File::from_data(pdf(), "count.pdf")],
    )
    .await
    .assert_redirect();
    let file = latest().await?;
    let url = format!("/alpha/attachments/{}/removal", file.id);

    let first = app.post(&url).acting_as(&ana).json(json!({}));
    let second = app.post(&url).acting_as(&ana).json(json!({}));
    let first = laravel::task::spawn(async move { first.await.status().as_u16() });
    let second = laravel::task::spawn(async move { second.await.status().as_u16() });
    let statuses = [first.await?, second.await?];
    assert!(statuses.iter().all(|status| *status == 302), "{statuses:?}");

    assert!(reload(&file).await.is_removed());
    assert_eq!(count(&entries("attachment", file.id).await?, "attachment.removed"), 1);
    Ok(())
}

/// Removing a file already deleted for good changes nothing and writes nothing.
#[laravel::test]
async fn removing_a_deleted_file_is_a_no_op(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@access-edges.test").await?;
    let root = super_admin("root@access-edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload_to(
        &app,
        &ana,
        "product",
        bolt.id,
        "",
        vec![File::from_data(pdf(), "count.pdf")],
    )
    .await
    .assert_redirect();
    let file = latest().await?;
    remove_as(&app, &ana, &file).await.assert_redirect();
    delete_as(&app, &root, &file).await.assert_redirect();
    let before = reload(&file).await;

    remove_as(&app, &ana, &file).await.assert_redirect();
    let after = reload(&file).await;
    assert_eq!(after.removed_at, before.removed_at);
    assert_eq!(after.removed_by, before.removed_by);
    let rows = entries("attachment", file.id).await?;
    assert_eq!(
        (count(&rows, "attachment.removed"), count(&rows, "attachment.deleted")),
        (1, 1)
    );
    Ok(())
}

#[laravel::test]
async fn the_31st_removal_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@access-edges.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let note = app::notes::post(
        &ana,
        &s.alpha,
        &app::records::Target::Product(bolt.clone()),
        "Files",
        &[],
    )
    .await?;
    let mut files = Vec::new();
    for n in 0..31 {
        files.push(crate::support::attach(&note, &format!("f{n}.pdf"), &pdf()).await?);
    }

    app.freeze_time();
    for file in &files[..30] {
        remove_as(&app, &ana, file).await.assert_redirect();
    }
    remove_as(&app, &ana, &files[30]).await.assert_status(429);
    assert!(!reload(&files[30]).await.is_removed());
    Ok(())
}

/// A PO's file follows `purchase-orders:view`/`:edit`; a supplier-only contact's file follows
/// `suppliers:*`, so a customers-only editor neither opens nor removes it.
#[laravel::test]
async fn po_and_contact_files_follow_their_own_permissions(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let buyer = member_in(
        &s.alpha,
        "Bea Buyer",
        "bea@access-edges.test",
        &["purchase_manager", "inventory_manager"],
    )
    .await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "2")]).await?;

    upload_to(
        &app,
        &buyer,
        "purchase_order",
        order.id,
        "",
        vec![File::from_data(pdf(), "quote.pdf")],
    )
    .await
    .assert_redirect();
    let po_file = latest().await?;
    upload_to(
        &app,
        &buyer,
        "partner",
        acme.id,
        "",
        vec![File::from_data(pdf(), "terms.pdf")],
    )
    .await
    .assert_redirect();
    let contact_file = latest().await?;

    // Views POs only.
    let po_viewer = member_in(&s.alpha, "Pat Viewer", "pat@access-edges.test", &[]).await?;
    override_access(&s.alpha, &po_viewer, &[(Permission::PurchaseOrdersView, true)]).await?;
    assert_eq!(open(&app, &po_viewer, &po_file, "original").await, 200);
    assert_eq!(open(&app, &po_viewer, &po_file, "view").await, 200);
    assert_eq!(open(&app, &po_viewer, &contact_file, "original").await, 403);
    remove_as(&app, &po_viewer, &po_file).await.assert_forbidden();

    // Edits customers, not suppliers.
    let sales = member_in(&s.alpha, "Sal Sales", "sal@access-edges.test", &[]).await?;
    override_access(
        &s.alpha,
        &sales,
        &[(Permission::CustomersView, true), (Permission::CustomersEdit, true)],
    )
    .await?;
    assert_eq!(open(&app, &sales, &contact_file, "original").await, 403);
    assert_eq!(open(&app, &sales, &po_file, "original").await, 403);
    remove_as(&app, &sales, &contact_file).await.assert_forbidden();

    assert!(!reload(&po_file).await.is_removed());
    assert!(!reload(&contact_file).await.is_removed());

    // The PO's editor removes it: the entry names the PO.
    remove_as(&app, &buyer, &po_file).await.assert_redirect();
    let rows = entries("attachment", po_file.id).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].record_label, format!("quote.pdf on {}", order.number));
    assert_eq!(
        (rows[0].subject_type.as_str(), rows[0].subject_id),
        ("purchase_order", order.id)
    );
    Ok(())
}

// --- Leaks --------------------------------------------------------------------------------------

/// After Remove: Beta's page of the shared product shows neither the note nor the file nor the
/// entry; the Audit log of someone who can't view POs doesn't list a PO file's removal; a member
/// without the product's view permission opens none of it.
#[laravel::test]
async fn a_removed_files_name_never_reaches_people_who_cant_see_it(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = member_in(
        &s.alpha,
        "Ana Reyes",
        "ana@access-edges.test",
        &["inventory_manager", "purchase_manager", app::access::ADMINISTRATOR],
    )
    .await?;
    // Owned by Beta, shared.
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let order = purchase_order(&s.alpha, &acme, &ana, vec![po_line(&bolt, "1", "2")]).await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@access-edges.test").await?;

    upload_to(
        &app,
        &ana,
        "product",
        bolt.id,
        "",
        vec![File::from_data(pdf(), "secret-bolt.pdf")],
    )
    .await
    .assert_redirect();
    let product_file = latest().await?;
    upload_to(
        &app,
        &ana,
        "purchase_order",
        order.id,
        "",
        vec![File::from_data(pdf(), "secret-po.pdf")],
    )
    .await
    .assert_redirect();
    let po_file = latest().await?;
    remove_as(&app, &ana, &product_file).await.assert_redirect();
    remove_as(&app, &ana, &po_file).await.assert_redirect();

    // Beta, owner of the product, sees nothing of it.
    let beta_page = format!("/beta/products/{}", bolt.id);
    let notes = page_notes(&app, &ben, beta_page.clone()).await;
    let history = page_history(&app, &ben, beta_page).await;
    let text = serde_json::to_string(&(notes, history)).unwrap();
    assert!(!text.contains("secret-bolt"), "{text}");
    let audit = app.get("/beta/settings/audit").acting_as(&ben).await;
    let audit = audit.assert_ok().assert_inertia();
    let text = serde_json::to_string(&audit.prop("entries")).unwrap();
    assert!(!text.contains("secret"), "{text}");

    // An Alpha auditor who can't view POs: the product file's removal lists, the PO file's doesn't.
    let auditor = member_in(&s.alpha, "Aud Itor", "aud@access-edges.test", &[]).await?;
    override_access(
        &s.alpha,
        &auditor,
        &[(Permission::AuditView, true), (Permission::ProductsView, true)],
    )
    .await?;
    let audit = app.get("/alpha/settings/audit").acting_as(&auditor).await;
    let audit = audit.assert_ok().assert_inertia();
    let text = serde_json::to_string(&audit.prop("entries")).unwrap();
    assert!(text.contains("secret-bolt.pdf on Hex bolt M8"), "{text}");
    assert!(!text.contains("secret-po"), "{text}");

    // A member who can't view products: the page and every version are refused.
    let stranger = member_in(&s.alpha, "Sid Stranger", "sid@access-edges.test", &[]).await?;
    app.get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&stranger)
        .await
        .assert_forbidden();
    for version in VERSIONS {
        assert_eq!(open(&app, &stranger, &product_file, version).await, 403);
    }

    // The notes prop of a removed file holds who and when, never a path.
    let notes = page_notes(&app, &ana, format!("/alpha/products/{}", bolt.id)).await;
    let entry: &Value = &notes[0]["attachments"][0];
    assert_eq!(entry["removed"]["byName"], "Ana Reyes");
    let text = entry.to_string();
    for leak in ["companies/", "original", product_file.folder.to_string().as_str()] {
        assert!(!text.contains(leak), "{text}");
    }
    Ok(())
}

/// The removal entry shows on the contact's page in this company, for someone who views it.
#[laravel::test]
async fn a_contact_files_removal_shows_on_its_history(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let sam = member_in(&s.alpha, "Sam Sales", "sam@access-edges.test", &["sales_manager"]).await?;
    let northwind = customer(&s.alpha, "Northwind Retail").await?;

    upload_to(
        &app,
        &sam,
        "partner",
        northwind.id,
        "Signed",
        vec![File::from_data(pdf(), "contract.pdf")],
    )
    .await
    .assert_redirect();
    let file = latest().await?;
    remove_as(&app, &sam, &file).await.assert_redirect();

    let history = page_history(&app, &sam, format!("/alpha/contacts/{}", northwind.id)).await;
    let removed: Vec<&Value> = history
        .iter()
        .filter(|entry| entry["event"] == "attachment.removed")
        .collect();
    assert_eq!(removed.len(), 1, "{history:?}");
    assert_eq!(removed[0]["recordLabel"], "contract.pdf on Northwind Retail");
    Ok(())
}

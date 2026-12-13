//! Sprint 16 slice 4: the note box's paperclip. The product, contact and PO pages say whether the
//! user may attach files there (`canAttach`, `Target::can_attach`), and an upload sent the way the
//! note box sends it (Inertia's form data, with indexed `files[0]` and `mentions[0]`) is accepted.

use crate::support::{
    customer, customer_and_supplier, join, jpeg, manager_of, member_in, notifications_of, override_access, pdf,
    po_line, product, purchase_order, put_in_groups, supplier, two_companies,
};
use app::access::Permission;
use app::models::{Attachment, User};
use laravel::http::client::Attachment as File;
use laravel::model::create;
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::Value;

/// The page's `canAttach` prop as `user` sees it.
async fn can_attach(app: &Application, user: &User, url: String) -> bool {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("canAttach")
        .and_then(Value::as_bool)
        .expect("a canAttach flag")
}

async fn super_admin() -> laravel::Result<User> {
    create!(User::factory() { name: "Sue Super", email: "sue@notebox.test", is_super_admin: true }).await
}

#[laravel::test]
async fn products_offer_the_paperclip_with_products_edit(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let editor = manager_of(&s.alpha, "Ana Reyes", "ana@notebox.test").await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@notebox.test", &["inventory_user"]).await?;
    let sue = super_admin().await?;
    let url = format!("/alpha/products/{}", bolt.id);

    assert!(can_attach(&app, &editor, url.clone()).await);
    assert!(!can_attach(&app, &viewer, url.clone()).await);
    assert!(can_attach(&app, &sue, url).await);

    Ok(())
}

#[laravel::test]
async fn a_shared_product_follows_the_permissions_of_the_company_it_is_opened_in(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    // Edits products in Alpha, only views them in Beta.
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@notebox.test").await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;

    assert!(can_attach(&app, &ana, format!("/alpha/products/{}", bolt.id)).await);
    assert!(!can_attach(&app, &ana, format!("/beta/products/{}", bolt.id)).await);

    Ok(())
}

#[laravel::test]
async fn contacts_follow_the_edit_permission_of_a_role_they_have(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let shop = customer(&s.alpha, "Corner Shop").await?;
    let both = customer_and_supplier(&s.alpha, "Two Way Trading").await?;
    let buyer = member_in(&s.alpha, "Pia Buyer", "pia@notebox.test", &["purchase_user"]).await?;
    let seller = member_in(&s.alpha, "Sal Seller", "sal@notebox.test", &["sales_own"]).await?;
    let looker = member_in(&s.alpha, "Lou Looker", "lou@notebox.test", &["purchase_user"]).await?;
    override_access(&s.alpha, &looker, &[(Permission::SuppliersEdit, false)]).await?;

    assert!(can_attach(&app, &buyer, format!("/alpha/contacts/{}", acme.id)).await);
    assert!(can_attach(&app, &seller, format!("/alpha/contacts/{}", shop.id)).await);
    // A customer that is also a supplier: either role's edit permission is enough.
    assert!(can_attach(&app, &buyer, format!("/alpha/contacts/{}", both.id)).await);
    assert!(can_attach(&app, &seller, format!("/alpha/contacts/{}", both.id)).await);
    // Sees suppliers, may not edit them: text notes only.
    assert!(!can_attach(&app, &looker, format!("/alpha/contacts/{}", acme.id)).await);

    Ok(())
}

#[laravel::test]
async fn purchase_orders_need_purchase_orders_edit_and_stay_in_their_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let buyer = member_in(&s.alpha, "Pia Buyer", "pia@notebox.test", &["purchase_user"]).await?;
    let clerk = member_in(&s.alpha, "Will Warehouse", "will@notebox.test", &["inventory_user"]).await?;
    let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "5", "12.5")]).await?;
    let url = format!("/alpha/purchase-orders/{}", order.id);

    assert!(can_attach(&app, &buyer, url.clone()).await);
    // Warehouse staff see POs to receive them, but don't attach files to them.
    assert!(!can_attach(&app, &clerk, url).await);

    let beta_buyer = member_in(&s.beta, "Bo Beta", "bo@notebox.test", &["purchase_user"]).await?;
    crate::support::assert_cannot_reach(&app, &beta_buyer, &format!("/beta/purchase-orders/{}", order.id)).await;

    Ok(())
}

#[laravel::test]
async fn an_upload_sent_as_the_note_box_sends_it_is_accepted(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@notebox.test").await?;
    let vic = member_in(&s.alpha, "Vic Viewer", "vic@notebox.test", &["inventory_user"]).await?;

    // Inertia turns `{ files: [a, b], mentions: [id] }` into indexed form fields.
    app.post("/alpha/attachments")
        .acting_as(&ana)
        .header("accept", "application/json")
        .form([
            ("record_type", "product".to_owned()),
            ("record_id", bolt.id.to_string()),
            ("body", "Shelf photo, @Vic Viewer.".to_owned()),
            ("mentions[0]", vic.id.to_string()),
        ])
        .attach("files[0]", File::from_data(jpeg(800, 600), "shelf.jpg"))
        .attach("files[1]", File::from_data(pdf(), "count.pdf"))
        .await
        .assert_redirect();

    let names: Vec<String> = Attachment::query()
        .filter(Attachment::record_id.eq(bolt.id))
        .order_by(Attachment::id)
        .get()
        .await?
        .into_iter()
        .map(|attachment| attachment.original_name)
        .collect();
    assert_eq!(names, ["shelf.jpg", "count.pdf"]);
    assert_eq!(notifications_of(&vic).await?.len(), 1);

    Ok(())
}

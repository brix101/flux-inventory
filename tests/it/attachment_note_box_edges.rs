//! Sprint 16 slice 4, edges: the note box's paperclip (`canAttach`) for each record type, user and
//! override, super admins, Beta's own users, archived and hidden-here records, and every PO state.
//! Each case also posts a file the way the note box does, so the paperclip is shown exactly when
//! the upload would be accepted (the button is never the only guard).

use crate::support::{
    customer, customer_and_supplier, join, manager_of, member_in, override_access, pdf, po_line, product,
    purchase_order, put_in_groups, set_po_state, supplier, two_companies,
};
use app::access::Permission;
use app::models::{Attachment, PoState, User};
use laravel::http::client::Attachment as File;
use laravel::model::{create, update};
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::Value;

/// The page's `canAttach` prop as `user` sees it at `url`.
async fn can_attach(app: &Application, user: &User, url: &str) -> bool {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("canAttach")
        .and_then(Value::as_bool)
        .expect("a canAttach flag")
}

/// The status of a one-PDF note posted to `record_type` `id` in `code`, as the note box posts it.
async fn upload_status(app: &Application, user: &User, code: &str, record_type: &str, id: i64) -> u16 {
    app.post(format!("/{code}/attachments"))
        .acting_as(user)
        .header("accept", "application/json")
        .form([
            ("record_type", record_type.to_owned()),
            ("record_id", id.to_string()),
            ("body", String::new()),
        ])
        .attach("files[0]", File::from_data(pdf(), "count.pdf"))
        .await
        .status()
        .as_u16()
}

/// The paperclip shows exactly when the upload goes through: shown → accepted (a redirect back),
/// hidden → 403.
async fn assert_paperclip(
    app: &Application,
    user: &User,
    code: &str,
    record_type: &str,
    id: i64,
    page: &str,
    expected: bool,
) {
    assert_eq!(can_attach(app, user, page).await, expected, "canAttach on {page}");
    let status = upload_status(app, user, code, record_type, id).await;
    if expected {
        assert!(
            (300..400).contains(&status),
            "upload on {page} should be accepted, got {status}"
        );
    } else {
        assert_eq!(status, 403, "upload on {page} should be refused");
    }
}

async fn super_admin(email: &str) -> laravel::Result<User> {
    create!(User::factory() { name: "Sue Super", email: email, is_super_admin: true }).await
}

#[laravel::test]
async fn overrides_grant_and_deny_the_paperclip_on_products(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    // An Inventory: User given `products:edit` by an override may attach.
    let granted = member_in(&s.alpha, "Gus Granted", "gus@box.test", &["inventory_user"]).await?;
    override_access(&s.alpha, &granted, &[(Permission::ProductsEdit, true)]).await?;
    assert_paperclip(&app, &granted, "alpha", "product", bolt.id, &page, true).await;

    // An Inventory: Manager denied `products:edit` may not.
    let denied = member_in(&s.alpha, "Dee Denied", "dee@box.test", &["inventory_manager"]).await?;
    override_access(&s.alpha, &denied, &[(Permission::ProductsEdit, false)]).await?;
    assert_paperclip(&app, &denied, "alpha", "product", bolt.id, &page, false).await;

    // Like the seeded ana: Administrator, Sales Manager and Inventory User, no `products:edit`.
    let ana = member_in(
        &s.alpha,
        "Ana Admin",
        "ana@box.test",
        &["settings_admin", "sales_manager", "inventory_user"],
    )
    .await?;
    assert_paperclip(&app, &ana, "alpha", "product", bolt.id, &page, false).await;

    // Purchase: User sees products but doesn't edit them.
    let buyer = member_in(&s.alpha, "Pia Buyer", "pia@box.test", &["purchase_user"]).await?;
    assert_paperclip(&app, &buyer, "alpha", "product", bolt.id, &page, false).await;

    assert_eq!(Attachment::query().get().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn super_admins_get_the_paperclip_on_every_record_in_any_company(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let shop = customer(&s.beta, "Corner Shop").await?;
    let buyer = member_in(&s.beta, "Bo Beta", "bo@box.test", &["purchase_user"]).await?;
    let beta_acme = supplier(&s.beta, "Beta Supply").await?;
    let order = purchase_order(&s.beta, &beta_acme, &buyer, vec![po_line(&bolt, "1", "2")]).await?;
    // Not a member of either company.
    let sue = super_admin("sue@box.test").await?;

    for (code, record_type, id, page) in [
        ("alpha", "product", bolt.id, format!("/alpha/products/{}", bolt.id)),
        ("beta", "product", bolt.id, format!("/beta/products/{}", bolt.id)),
        ("alpha", "partner", acme.id, format!("/alpha/contacts/{}", acme.id)),
        ("beta", "partner", shop.id, format!("/beta/contacts/{}", shop.id)),
        (
            "beta",
            "purchase_order",
            order.id,
            format!("/beta/purchase-orders/{}", order.id),
        ),
    ] {
        assert_paperclip(&app, &sue, code, record_type, id, &page, true).await;
    }

    // Even a super admin can't attach to Beta's PO through Alpha.
    assert_eq!(
        upload_status(&app, &sue, "alpha", "purchase_order", order.id).await,
        404
    );
    Ok(())
}

#[laravel::test]
async fn beta_users_get_the_paperclip_by_their_beta_groups_only(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    // Like the seeded ben: Beta's Administrator, Inventory Manager and Purchase Manager.
    let ben = manager_of(&s.beta, "Ben Beta", "ben@box.test").await?;
    put_in_groups(&s.beta, &ben, &["purchase_manager"]).await?;
    let beta_supply = supplier(&s.beta, "Beta Supply").await?;
    let order = purchase_order(&s.beta, &beta_supply, &ben, vec![po_line(&bolt, "1", "2")]).await?;

    assert_paperclip(
        &app,
        &ben,
        "beta",
        "product",
        bolt.id,
        &format!("/beta/products/{}", bolt.id),
        true,
    )
    .await;
    assert_paperclip(
        &app,
        &ben,
        "beta",
        "partner",
        beta_supply.id,
        &format!("/beta/contacts/{}", beta_supply.id),
        true,
    )
    .await;
    assert_paperclip(
        &app,
        &ben,
        "beta",
        "purchase_order",
        order.id,
        &format!("/beta/purchase-orders/{}", order.id),
        true,
    )
    .await;

    // Alpha's product, through Alpha: ben isn't a member there.
    crate::support::assert_cannot_reach(&app, &ben, &format!("/alpha/products/{}", bolt.id)).await;
    let status = upload_status(&app, &ben, "alpha", "product", bolt.id).await;
    assert!(status == 403 || status == 404, "got {status}");

    // Like the seeded dana: edits products in Alpha, only views them in Beta.
    let dana = member_in(
        &s.alpha,
        "Dana Dual",
        "dana@box.test",
        &["inventory_manager", "purchase_user"],
    )
    .await?;
    join(&s.beta, &dana).await?;
    put_in_groups(&s.beta, &dana, &["sales_manager", "inventory_user"]).await?;
    assert_paperclip(
        &app,
        &dana,
        "alpha",
        "product",
        bolt.id,
        &format!("/alpha/products/{}", bolt.id),
        true,
    )
    .await;
    assert_paperclip(
        &app,
        &dana,
        "beta",
        "product",
        bolt.id,
        &format!("/beta/products/{}", bolt.id),
        false,
    )
    .await;
    // Sales Manager in Beta edits customers there; Beta's PO is Purchase's (she only views it).
    let shop = customer(&s.beta, "Corner Shop").await?;
    assert_paperclip(
        &app,
        &dana,
        "beta",
        "partner",
        shop.id,
        &format!("/beta/contacts/{}", shop.id),
        true,
    )
    .await;
    assert_paperclip(
        &app,
        &dana,
        "beta",
        "purchase_order",
        order.id,
        &format!("/beta/purchase-orders/{}", order.id),
        false,
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn a_contact_needs_the_edit_permission_of_a_role_it_has(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let shop = customer(&s.alpha, "Corner Shop").await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let both = customer_and_supplier(&s.alpha, "Two Way Trading").await?;

    // Edits suppliers and views customers: a customer-only contact gets no paperclip.
    let buyer = member_in(&s.alpha, "Pia Buyer", "pia@box.test", &["purchase_user", "viewer"]).await?;
    let shop_page = format!("/alpha/contacts/{}", shop.id);
    assert_paperclip(&app, &buyer, "alpha", "partner", shop.id, &shop_page, false).await;

    // Sales: own documents denied `customers:edit`, but given `suppliers:edit`: the contact that
    // is both takes files through its supplier role.
    let seller = member_in(&s.alpha, "Sal Seller", "sal@box.test", &["sales_own", "viewer"]).await?;
    override_access(
        &s.alpha,
        &seller,
        &[(Permission::CustomersEdit, false), (Permission::SuppliersEdit, true)],
    )
    .await?;
    assert_paperclip(&app, &seller, "alpha", "partner", shop.id, &shop_page, false).await;
    assert_paperclip(
        &app,
        &seller,
        "alpha",
        "partner",
        both.id,
        &format!("/alpha/contacts/{}", both.id),
        true,
    )
    .await;
    assert_paperclip(
        &app,
        &seller,
        "alpha",
        "partner",
        acme.id,
        &format!("/alpha/contacts/{}", acme.id),
        true,
    )
    .await;

    // A Viewer sees every contact and edits none.
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@box.test", &["viewer"]).await?;
    assert_paperclip(
        &app,
        &viewer,
        "alpha",
        "partner",
        both.id,
        &format!("/alpha/contacts/{}", both.id),
        false,
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn archived_and_hidden_here_records_keep_the_paperclip(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let boss = manager_of(&s.alpha, "Ada Admin", "ada@box.test").await?;
    put_in_groups(&s.alpha, &boss, &["sales_manager", "purchase_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&boss)
        .await
        .assert_redirect();
    app.post(format!("/alpha/products/{}/company-archive", nut.id))
        .acting_as(&boss)
        .await
        .assert_redirect();
    app.post(format!("/alpha/contacts/{}/archive", acme.id))
        .acting_as(&boss)
        .await
        .assert_redirect();

    let editor = member_in(
        &s.alpha,
        "Eve Editor",
        "eve@box.test",
        &["inventory_manager", "sales_own"],
    )
    .await?;
    for (record_type, id, page) in [
        ("product", bolt.id, format!("/alpha/products/{}", bolt.id)),
        ("product", nut.id, format!("/alpha/products/{}", nut.id)),
        ("partner", acme.id, format!("/alpha/contacts/{}", acme.id)),
    ] {
        assert_paperclip(&app, &editor, "alpha", record_type, id, &page, true).await;
    }

    // An archived record doesn't give a viewer the paperclip either.
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@box.test", &["viewer"]).await?;
    assert_paperclip(
        &app,
        &viewer,
        "alpha",
        "product",
        bolt.id,
        &format!("/alpha/products/{}", bolt.id),
        false,
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn a_po_offers_the_paperclip_in_every_state(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let buyer = member_in(&s.alpha, "Pia Buyer", "pia@box.test", &["purchase_user"]).await?;
    let clerk = member_in(&s.alpha, "Will Warehouse", "will@box.test", &["inventory_user"]).await?;

    for state in PoState::ALL {
        let order = purchase_order(&s.alpha, &acme, &buyer, vec![po_line(&bolt, "1", "2")]).await?;
        let order = set_po_state(&order, state).await?;
        let page = format!("/alpha/purchase-orders/{}", order.id);
        assert_paperclip(&app, &buyer, "alpha", "purchase_order", order.id, &page, true).await;
        assert_paperclip(&app, &clerk, "alpha", "purchase_order", order.id, &page, false).await;
    }
    Ok(())
}

#[laravel::test]
async fn losing_the_permission_hides_the_paperclip_on_the_next_load(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let mut bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);
    let editor = member_in(&s.alpha, "Eve Editor", "eve@box.test", &["inventory_manager"]).await?;
    assert!(can_attach(&app, &editor, &page).await);

    override_access(&s.alpha, &editor, &[(Permission::ProductsEdit, false)]).await?;
    assert!(!can_attach(&app, &editor, &page).await);
    assert_eq!(upload_status(&app, &editor, "alpha", "product", bolt.id).await, 403);

    // A rename by someone else doesn't change it either way.
    app::audit::transaction(async || {
        update!(bolt {
            name: "Hex bolt M8 zinc"
        })
        .await?;
        Ok(())
    })
    .await?;
    assert!(!can_attach(&app, &editor, &page).await);
    Ok(())
}

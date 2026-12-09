//! Contact page tests (Sprint 9, slice 2): creating a contact, its shared details, owner,
//! roles, duplicates, archiving, and who may do each.

use crate::support::{
    assert_cannot_reach, contact_edit_form, contact_form, customer, entries, member_in, page_history, sales_managers,
    set_terms, supplier, two_companies, with_changes,
};
use app::models::{Partner, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn super_admin() -> laravel::Result<User> {
    create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await
}

async fn find(name: &str) -> laravel::Result<Partner> {
    Partner::query().filter(Partner::name.eq(name)).first_or_fail().await
}

fn names(companies: &Value) -> Vec<String> {
    companies
        .as_array()
        .expect("a list")
        .iter()
        .map(|company| company["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

async fn used_by(app: &Application, user: &User, url: &str) -> Vec<String> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    names(page.prop("partner.usedBy").expect("usedBy"))
}

// --- Creating -----------------------------------------------------------------------------

#[laravel::test]
async fn a_contact_created_in_alpha_opens_in_beta_and_is_owned_by_alpha(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;

    let response = app
        .post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({
                "tax_id": "123-456-789 000",
                "email": "  Sales@Acme.PH ",
                "phone": "  ",
                "address": "1 Rizal St\nManila",
            }),
        ))
        .await;
    let acme = find("Acme Trading").await?;
    response.assert_redirect_to(format!("/alpha/contacts/{}", acme.id));
    assert_eq!(acme.owner_company_id, s.alpha.id);
    assert_eq!(acme.tax_id.as_deref(), Some("123-456-789 000"));
    assert_eq!(acme.email.as_deref(), Some("sales@acme.ph"));
    assert_eq!(acme.phone, None);
    assert_eq!(acme.address.as_deref(), Some("1 Rizal St\nManila"));
    assert!(acme.is_customer && !acme.is_supplier && acme.active);

    let url = format!("/beta/contacts/{}", acme.id);
    let page = app.get(&url).acting_as(&s.beta_user).await.assert_ok().assert_inertia();
    page.component("contacts/Form")
        .equals("partner.name", "Acme Trading")
        .equals("partner.ownerCompany.name", "Alpha")
        .equals("partner.taxId", "123-456-789 000")
        .equals("partner.isCustomer", true)
        .equals("partner.usedBy", json!([]))
        .equals("settings.active", true)
        .equals("settings.customerPaymentDays", Value::Null)
        .equals("can.editShared", true)
        .equals("can.changeOwner", false);

    let history = page_history(&app, &s.beta_user, url).await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["event"], "created");

    Ok(())
}

#[laravel::test]
async fn the_new_contact_page_offers_the_roles_the_user_may_create(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@buyer.test", &["purchase_user"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;

    app.get("/alpha/contacts/create?role=supplier")
        .acting_as(&sales)
        .await
        .assert_ok()
        .assert_inertia()
        .component("contacts/Form")
        .equals("partner", Value::Null)
        .equals("can.create.customer", true)
        .equals("can.create.supplier", false)
        // Not a role they may create, so nothing is preselected.
        .equals("role", Value::Null);
    app.get("/alpha/contacts/create?role=supplier")
        .acting_as(&buyer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("role", "supplier")
        .equals("can.create.customer", false);
    app.get("/alpha/contacts/create")
        .acting_as(&viewer)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn creating_needs_the_create_permission_of_each_role(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@buyer.test", &["purchase_user"]).await?;
    let both = member_in(&s.alpha, "Bo Both", "bo@both.test", &["sales_own", "purchase_user"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let supplier_form = with_changes(
        contact_form("Bolt Supply"),
        json!({ "is_customer": false, "is_supplier": true }),
    );
    let both_form = with_changes(contact_form("Bolt Supply"), json!({ "is_supplier": true }));

    for (user, body) in [
        (&sales, &supplier_form),
        (&sales, &both_form),
        (&buyer, &both_form),
        (&viewer, &contact_form("Bolt Supply")),
    ] {
        app.post("/alpha/contacts")
            .acting_as(user)
            .json(body.clone())
            .await
            .assert_forbidden();
    }
    assert!(Partner::query().first().await?.is_none());

    app.post("/alpha/contacts")
        .acting_as(&buyer)
        .json(supplier_form)
        .await
        .assert_redirect();
    app.post("/alpha/contacts")
        .acting_as(&both)
        .json(with_changes(both_form, json!({ "name": "Both Ways" })))
        .await
        .assert_redirect();
    let both_ways = find("Both Ways").await?;
    assert!(both_ways.is_customer && both_ways.is_supplier);

    Ok(())
}

#[laravel::test]
async fn the_contact_form_is_validated(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;

    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({ "is_customer": false, "email": "not-an-email", "tax_id": " -./ " }),
        ))
        .await
        .assert_invalid(&["email", "tax_id"]);
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({ "is_customer": false }),
        ))
        .await
        .assert_invalid_messages(&[("is_customer", "Pick Customer, Supplier or both.")]);
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(contact_form("Acme Trading"), json!({ "tax_id": "12#45" })))
        .await
        .assert_invalid(&["tax_id"]);
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form(&"n".repeat(256)),
            json!({
                "tax_id": "1".repeat(33),
                "phone": "1".repeat(51),
                "address": "a".repeat(1001),
            }),
        ))
        .await
        .assert_invalid(&["name", "tax_id", "phone", "address"]);
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(contact_form(""))
        .await
        .assert_invalid(&["name"]);
    assert!(Partner::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_duplicate_tax_id_or_email_is_refused_naming_the_contact(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({ "tax_id": "ab-123-456", "email": "sales@acme.ph" }),
        ))
        .await
        .assert_redirect();
    let acme = find("Acme Trading").await?;

    // Other punctuation, spaces or letter case are the same tax id; another case the same email.
    for tax_id in ["AB123456", "ab 123.456", "Ab/123/456"] {
        app.post("/beta/contacts")
            .acting_as(&s.beta_user)
            .json(with_changes(contact_form("Copy"), json!({ "tax_id": tax_id })))
            .await
            .assert_invalid_messages(&[("tax_id", "Already used by Acme Trading.")]);
    }
    app.post("/beta/contacts")
        .acting_as(&s.beta_user)
        .json(with_changes(contact_form("Copy"), json!({ "email": "SALES@Acme.ph" })))
        .await
        .assert_invalid_messages(&[("email", "Already used by Acme Trading.")]);

    // Its own tax id, typed another way, is fine on its own page; so is the same name.
    let url = format!("/alpha/contacts/{}", acme.id);
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(contact_edit_form(
            &acme,
            json!({ "tax_id": "AB 123 456", "email": "Sales@acme.ph" }),
        ))
        .await
        .assert_redirect();
    assert_eq!(find("Acme Trading").await?.tax_id.as_deref(), Some("AB 123 456"));
    app.post("/beta/contacts")
        .acting_as(&s.beta_user)
        .json(contact_form("Acme Trading"))
        .await
        .assert_redirect();

    // An archived contact still holds both, and another contact can't take them in an edit.
    app.post(format!("{url}/archive"))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    app.post("/beta/contacts")
        .acting_as(&s.beta_user)
        .json(with_changes(contact_form("Copy"), json!({ "email": "sales@acme.ph" })))
        .await
        .assert_invalid_messages(&[("email", "Already used by Acme Trading (archived).")]);
    let other = customer(&s.beta, "Other Trading").await?;
    app.put(format!("/beta/contacts/{}", other.id))
        .acting_as(&s.beta_user)
        .json(contact_edit_form(&other, json!({ "tax_id": "ab123456" })))
        .await
        .assert_invalid_messages(&[("tax_id", "Already used by Acme Trading (archived).")]);
    assert_eq!(Partner::find_or_fail(other.id).await?.tax_id, None);

    Ok(())
}

// --- Shared details -----------------------------------------------------------------------

#[laravel::test]
async fn renaming_needs_partners_edit_in_the_current_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let url = format!("/beta/contacts/{}", acme.id);
    let sales = member_in(&s.beta, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;
    let manager = member_in(&s.beta, "Max Manager", "max@manager.test", &["sales_manager"]).await?;

    app.get(&url)
        .acting_as(&sales)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can.editShared", false);
    app.put(&url)
        .acting_as(&sales)
        .json(contact_edit_form(&acme, json!({ "name": "Renamed" })))
        .await
        .assert_forbidden();
    assert_eq!(Partner::find_or_fail(acme.id).await?.name, "Acme Trading");

    // Alpha owns it; a manager in Beta renames it from Beta.
    app.put(&url)
        .acting_as(&manager)
        .json(contact_edit_form(
            &acme,
            json!({ "name": "Acme Trading Corp.", "phone": "" }),
        ))
        .await
        .assert_redirect();
    let renamed = Partner::find_or_fail(acme.id).await?;
    assert_eq!(renamed.name, "Acme Trading Corp.");
    assert_eq!(renamed.owner_company_id, s.alpha.id);
    assert_eq!(renamed.phone, None);
    let events: Vec<String> = entries("partner", acme.id)
        .await?
        .into_iter()
        .map(|entry| entry.event)
        .collect();
    assert_eq!(events.last().map(String::as_str), Some("updated"));

    Ok(())
}

#[laravel::test]
async fn only_a_super_admin_changes_the_owner(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let url = format!("/alpha/contacts/{}", acme.id);
    let moved_to = |owner: Value| contact_edit_form(&acme, json!({ "owner_company_id": owner }));

    // Ignored from anyone else, even an id that doesn't exist.
    for owner in [json!(s.beta.id), json!(999_999)] {
        app.put(&url)
            .acting_as(&s.alpha_user)
            .json(moved_to(owner))
            .await
            .assert_redirect();
        assert_eq!(Partner::find_or_fail(acme.id).await?.owner_company_id, s.alpha.id);
    }

    let admin = super_admin().await?;
    app.get(&url)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("can.changeOwner", true);
    app.put(&url)
        .acting_as(&admin)
        .json(moved_to(json!(999_999)))
        .await
        .assert_invalid(&["owner_company_id"]);
    app.put(&url)
        .acting_as(&admin)
        .json(moved_to(json!(s.beta.id)))
        .await
        .assert_redirect();
    assert_eq!(Partner::find_or_fail(acme.id).await?.owner_company_id, s.beta.id);

    // Leaving the field out keeps the owner.
    let mut without_owner = contact_edit_form(&acme, json!({}));
    without_owner
        .as_object_mut()
        .expect("an object")
        .remove("owner_company_id");
    app.put(&url)
        .acting_as(&admin)
        .json(without_owner)
        .await
        .assert_redirect();
    assert_eq!(Partner::find_or_fail(acme.id).await?.owner_company_id, s.beta.id);

    Ok(())
}

#[laravel::test]
async fn turning_a_role_on_or_off_needs_that_roles_create_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let url = format!("/alpha/contacts/{}", acme.id);
    // partners:edit and customers:create, no suppliers:create.
    let sales_manager = member_in(&s.alpha, "Sam Sales", "sam@sales.test", &["sales_manager"]).await?;
    // partners:edit and suppliers:create, no customers:create.
    let purchase_manager = member_in(&s.alpha, "Pat Purchase", "pat@purchase.test", &["purchase_manager"]).await?;
    let both = member_in(&s.alpha, "Bo Both", "bo@both.test", &["sales_manager", "purchase_user"]).await?;

    app.put(&url)
        .acting_as(&sales_manager)
        .json(contact_edit_form(&acme, json!({ "is_supplier": true })))
        .await
        .assert_forbidden();
    // Leaving the flags as they are needs no create permission.
    app.put(&url)
        .acting_as(&sales_manager)
        .json(contact_edit_form(&acme, json!({ "name": "Acme Trading Corp." })))
        .await
        .assert_redirect();

    app.put(&url)
        .acting_as(&both)
        .json(contact_edit_form(&acme, json!({ "is_supplier": true })))
        .await
        .assert_redirect();
    let acme = Partner::find_or_fail(acme.id).await?;
    assert!(acme.is_customer && acme.is_supplier);

    // Now a supplier too, so the purchase manager sees it, but may not take the customer away.
    app.put(&url)
        .acting_as(&purchase_manager)
        .json(contact_edit_form(&acme, json!({ "is_customer": false })))
        .await
        .assert_forbidden();
    assert!(Partner::find_or_fail(acme.id).await?.is_customer);

    Ok(())
}

#[laravel::test]
async fn a_sales_user_cannot_open_a_supplier_only_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolts = supplier(&s.alpha, "Bolt Supply").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // customers:view and partners:edit, no suppliers:view.
    let sales = member_in(&s.alpha, "Sam Sales", "sam@sales.test", &["sales_manager"]).await?;
    let url = format!("/alpha/contacts/{}", bolts.id);

    app.get(&url).acting_as(&sales).await.assert_forbidden();
    app.put(&url)
        .acting_as(&sales)
        .json(contact_edit_form(&bolts, json!({ "name": "Renamed" })))
        .await
        .assert_forbidden();
    app.post(format!("{url}/archive"))
        .acting_as(&sales)
        .json(json!({}))
        .await
        .assert_forbidden();
    let bolts = Partner::find_or_fail(bolts.id).await?;
    assert_eq!(bolts.name, "Bolt Supply");
    assert!(bolts.active);

    app.get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&sales)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn used_by_lists_other_companies_with_settings_never_this_one(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let alpha_url = format!("/alpha/contacts/{}", acme.id);
    let beta_url = format!("/beta/contacts/{}", acme.id);

    set_terms(&s.alpha, &acme, Some(30), None).await?;
    assert!(used_by(&app, &s.alpha_user, &alpha_url).await.is_empty());

    set_terms(&s.beta, &acme, Some(15), None).await?;
    assert_eq!(used_by(&app, &s.alpha_user, &alpha_url).await, ["Beta"]);
    assert_eq!(used_by(&app, &s.beta_user, &beta_url).await, ["Alpha"]);

    // A company that is no longer active doesn't count.
    let mut beta = s.beta.clone();
    app::audit::transaction(async || {
        update!(beta { is_active: false }).await?;
        Ok(())
    })
    .await?;
    assert!(used_by(&app, &s.alpha_user, &alpha_url).await.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_page_sends_this_companys_settings(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    set_terms(&s.beta, &acme, Some(15), Some(45)).await?;

    app.get(format!("/beta/contacts/{}", acme.id))
        .acting_as(&s.beta_user)
        .await
        .assert_inertia()
        .equals("settings.customerPaymentDays", 15)
        // Stored, but Acme is no supplier: terms of a role it doesn't have never show.
        .equals("settings.supplierPaymentDays", Value::Null)
        .equals("can.editCustomerTerms", true)
        .equals("can.editSupplierTerms", false)
        // A customer only: sales managers hold customers:delete.
        .equals("can.hide", true);
    app.get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_inertia()
        .equals("settings.customerPaymentDays", Value::Null);

    Ok(())
}

// --- Archive ------------------------------------------------------------------------------

#[laravel::test]
async fn archive_and_restore_need_partners_edit_and_are_logged(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let url = format!("/alpha/contacts/{}", acme.id);
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;

    app.post(format!("{url}/archive"))
        .acting_as(&sales)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert!(Partner::find_or_fail(acme.id).await?.active);

    // Allowed while another company uses it (the page asks first).
    set_terms(&s.beta, &acme, Some(15), None).await?;
    app.post(format!("{url}/archive"))
        .acting_as(&s.alpha_user)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!Partner::find_or_fail(acme.id).await?.active);

    // Still opens, shows it, and keeps its history.
    app.get(format!("/beta/contacts/{}", acme.id))
        .acting_as(&s.beta_user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("partner.active", false);

    app.delete(format!("{url}/archive"))
        .acting_as(&sales)
        .await
        .assert_forbidden();
    app.delete(format!("{url}/archive"))
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect();
    assert!(Partner::find_or_fail(acme.id).await?.active);

    let events: Vec<String> = entries("partner", acme.id)
        .await?
        .into_iter()
        .map(|entry| entry.event)
        .collect();
    assert_eq!(events, ["created", "partner.archived", "partner.restored"]);
    let history = page_history(&app, &s.alpha_user, url).await;
    assert!(history.iter().any(|entry| entry["event"] == "partner.archived"));

    Ok(())
}

// --- Company isolation --------------------------------------------------------------------

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_contact_urls(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.beta, "Acme Trading").await?;
    let url = format!("/beta/contacts/{}", acme.id);

    assert_cannot_reach(&app, &s.alpha_user, &url).await;
    assert_cannot_reach(&app, &s.alpha_user, "/beta/contacts/create").await;
    for response in [
        app.put(&url)
            .acting_as(&s.alpha_user)
            .json(contact_edit_form(&acme, json!({ "name": "Renamed" })))
            .await,
        app.post(format!("{url}/archive"))
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await,
        app.delete(format!("{url}/archive")).acting_as(&s.alpha_user).await,
        app.post("/beta/contacts")
            .acting_as(&s.alpha_user)
            .json(contact_form("Sneaky"))
            .await,
    ] {
        let status = response.status().as_u16();
        assert!(status == 403 || status == 404, "expected 403 or 404, got {status}");
    }
    let acme = Partner::find_or_fail(acme.id).await?;
    assert_eq!(acme.name, "Acme Trading");
    assert!(acme.active);
    assert!(
        Partner::query()
            .filter(Partner::name.eq("Sneaky"))
            .first()
            .await?
            .is_none()
    );

    // The same contact opens through Alpha's own URL: contacts are shared.
    app.get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_ok();

    Ok(())
}

//! The contact page (Sprint 9, slice 2), tried from the edges: history across companies,
//! isolation on every URL, who may see and change which contact, the role flags, the owner field,
//! tidying what was typed, tampered fields and no-op saves.

use crate::support::{
    TwoCompanies, assert_cannot_reach, contact_edit_form, contact_form, customer, customer_and_supplier, entries,
    gamma, join, member_in, page_history, put_in_groups, sales_managers, supplier, two_companies, with_changes,
};
use app::audit::{self, Record};
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{AuditLog, Company, CompanyPartner, Partner, User, ViewableRoles};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn audit_rows(app: &Application, user: &User, code: &str) -> Vec<Value> {
    let page = app
        .get(format!("/{code}/settings/audit?record_type=partner"))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows")
}

async fn count_entries(partner: &Partner) -> laravel::Result<usize> {
    Ok(entries(Partner::RECORD_TYPE, partner.id).await?.len())
}

async fn reload(partner: &Partner) -> laravel::Result<Partner> {
    Partner::find_or_fail(partner.id).await
}

fn status(code: u16) -> bool {
    code == 403 || code == 404
}

// --- History across companies ----------------------------------------------------------------

#[laravel::test]
async fn betas_rename_of_alphas_contact_is_one_entry_in_both_logs_and_every_page(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let ana = member_in(
        &s.alpha,
        "Ana Reyes",
        "ana@page.test",
        &["sales_manager", "settings_admin"],
    )
    .await?;
    let ben = member_in(
        &s.beta,
        "Ben Cruz",
        "ben@page.test",
        &["sales_manager", "settings_admin"],
    )
    .await?;
    let gil = member_in(
        &gamma,
        "Gil Gomez",
        "gil@page.test",
        &["sales_manager", "settings_admin"],
    )
    .await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    app.put(format!("/beta/contacts/{}", acme.id))
        .acting_as(&ben)
        .json(contact_edit_form(&acme, json!({ "name": "Acme Trading Corp" })))
        .await
        .assert_redirect();

    let renames: Vec<AuditLog> = entries(Partner::RECORD_TYPE, acme.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "updated")
        .collect();
    assert_eq!(renames.len(), 1, "one entry");
    assert_eq!(renames[0].company_id, Some(s.beta.id), "logged where it was made");
    assert_eq!(renames[0].owner_company_id, Some(s.alpha.id), "listed for the owner");
    assert_eq!(renames[0].user_name, "Ben Cruz");
    assert_eq!(renames[0].changes.0.len(), 1, "only the name changed");
    assert_eq!(renames[0].changes.0[0].field, "Name");
    assert_eq!(renames[0].changes.0[0].old.as_deref(), Some("Acme Trading"));
    assert_eq!(renames[0].changes.0[0].new.as_deref(), Some("Acme Trading Corp"));

    let is_rename = |row: &Value| row["recordType"] == "partner" && row["event"] == "updated";
    let in_beta: Vec<Value> = audit_rows(&app, &ben, "beta")
        .await
        .into_iter()
        .filter(is_rename)
        .collect();
    let in_alpha: Vec<Value> = audit_rows(&app, &ana, "alpha")
        .await
        .into_iter()
        .filter(is_rename)
        .collect();
    let in_gamma: Vec<Value> = audit_rows(&app, &gil, "gamma")
        .await
        .into_iter()
        .filter(is_rename)
        .collect();
    assert_eq!(in_beta.len(), 1, "in Beta's log, where it was made");
    assert_eq!(in_alpha.len(), 1, "in Alpha's log, the owner's");
    assert_eq!(in_alpha[0]["id"], in_beta[0]["id"], "the same entry");
    assert_eq!(in_alpha[0]["madeIn"], "Beta");
    assert!(in_gamma.is_empty(), "never in a third company's log");

    // The contact page shows it in every company, Gamma too (a shared record).
    for (user, code) in [(&ana, "alpha"), (&ben, "beta"), (&gil, "gamma")] {
        let history = page_history(&app, user, format!("/{code}/contacts/{}", acme.id)).await;
        assert!(
            history
                .iter()
                .any(|entry| entry["event"] == "updated" && entry["id"] == in_beta[0]["id"]),
            "the rename shows on {code}'s contact page"
        );
    }

    Ok(())
}

#[laravel::test]
async fn the_page_defers_its_history_and_sends_no_role(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    let response = app
        .get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.component("contacts/Form")
        .missing("history")
        .missing("role")
        .equals("company.code", "alpha")
        .equals("partner.id", acme.id)
        .equals("settings.active", true)
        .equals("settings.notes", Value::Null)
        .equals("can.create.customer", true)
        .equals("can.create.supplier", false);

    Ok(())
}

#[laravel::test]
async fn a_save_without_changes_writes_no_entry(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = create!(Partner::factory().customer() {
        name: "Acme Trading",
        owner_company: &s.alpha,
        email: Some("sales@acme.ph"),
        address: Some("1 Rizal St\nManila"),
        description: Some("Pays on time.\nCall first."),
    })
    .await?;
    let before = count_entries(&acme).await?;

    // Typed the way the server tidies it: the same email in capitals, blanks around the name.
    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .json(contact_edit_form(
            &acme,
            json!({ "name": "  Acme Trading ", "email": "Sales@ACME.ph", "phone": "" }),
        ))
        .await
        .assert_redirect();
    assert_eq!(count_entries(&acme).await?, before, "nothing changed, nothing logged");
    assert_eq!(reload(&acme).await?.name, "Acme Trading");

    Ok(())
}

#[laravel::test]
async fn refused_saves_write_no_entry_and_change_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    customer(&s.alpha, "Taken").await?;
    let url = format!("/alpha/contacts/{}", acme.id);
    let manager = member_in(&s.alpha, "Max Manager", "max@page.test", &["sales_manager"]).await?;
    let before = count_entries(&acme).await?;

    // Invalid; then a flag the user may not turn on (the 403 comes inside the transaction).
    app.put(&url)
        .acting_as(&manager)
        .json(contact_edit_form(&acme, json!({ "name": "Renamed", "email": "nope" })))
        .await
        .assert_invalid(&["email"]);
    app.put(&url)
        .acting_as(&manager)
        .json(contact_edit_form(
            &acme,
            json!({ "name": "Renamed", "is_supplier": true }),
        ))
        .await
        .assert_forbidden();

    let acme = reload(&acme).await?;
    assert_eq!(acme.name, "Acme Trading");
    assert!(!acme.is_supplier);
    assert_eq!(count_entries(&acme).await?, before);

    Ok(())
}

#[laravel::test]
async fn archiving_twice_logs_once(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let url = format!("/alpha/contacts/{}/archive", acme.id);

    for _ in 0..2 {
        app.post(&url)
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await
            .assert_redirect();
    }
    for _ in 0..2 {
        app.delete(&url).acting_as(&s.alpha_user).await.assert_redirect();
    }

    let events: Vec<String> = entries(Partner::RECORD_TYPE, acme.id)
        .await?
        .into_iter()
        .map(|entry| entry.event)
        .collect();
    assert_eq!(events, ["created", "partner.archived", "partner.restored"]);

    Ok(())
}

#[laravel::test]
async fn an_owner_change_is_logged_by_company_name(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@page.test", is_super_admin: true }).await?;

    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&admin)
        .json(contact_edit_form(&acme, json!({ "owner_company_id": s.beta.id })))
        .await
        .assert_redirect();

    let last = entries(Partner::RECORD_TYPE, acme.id).await?.pop().expect("an entry");
    assert_eq!(last.event, "updated");
    assert_eq!(last.changes.0.len(), 1);
    assert_eq!(last.changes.0[0].field, "Owner");
    assert_eq!(last.changes.0[0].old.as_deref(), Some("Alpha"));
    assert_eq!(last.changes.0[0].new.as_deref(), Some("Beta"));

    Ok(())
}

// --- Company isolation -----------------------------------------------------------------------

#[laravel::test]
async fn a_company_the_user_is_not_in_refuses_every_contact_url(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    // Beta's code, Gamma's code (exists, not a member) and a code that doesn't exist at all.
    let gamma = gamma().await?;
    for code in [s.beta.code.as_str(), gamma.code.as_str(), "nowhere"] {
        let url = format!("/{code}/contacts/{}", acme.id);
        assert_cannot_reach(&app, &s.alpha_user, &url).await;
        assert_cannot_reach(&app, &s.alpha_user, &format!("/{code}/contacts/create?role=customer")).await;
        let responses = [
            app.put(&url)
                .acting_as(&s.alpha_user)
                .json(contact_edit_form(&acme, json!({ "name": "Renamed" })))
                .await,
            app.post(format!("{url}/archive"))
                .acting_as(&s.alpha_user)
                .json(json!({}))
                .await,
            app.delete(format!("{url}/archive")).acting_as(&s.alpha_user).await,
            app.post(format!("/{code}/contacts"))
                .acting_as(&s.alpha_user)
                .json(contact_form("Sneaky"))
                .await,
        ];
        for response in responses {
            let code = response.status().as_u16();
            assert!(status(code), "expected 403 or 404, got {code}");
        }
    }

    let acme = reload(&acme).await?;
    assert_eq!(acme.name, "Acme Trading");
    assert!(acme.active);
    assert!(
        Partner::query()
            .filter(Partner::name.eq("Sneaky"))
            .first()
            .await?
            .is_none()
    );

    Ok(())
}

#[laravel::test]
async fn a_contact_that_does_not_exist_or_a_bad_id_is_not_found(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    for url in ["/alpha/contacts/999999", "/alpha/contacts/abc", "/alpha/contacts/-1"] {
        assert_cannot_reach(&app, &s.alpha_user, url).await;
        let response = app
            .put(url)
            .acting_as(&s.alpha_user)
            .json(contact_edit_form(&acme, json!({})))
            .await;
        let code = response.status().as_u16();
        assert!(status(code), "PUT {url}: expected 403 or 404, got {code}");
        let response = app
            .post(format!("{url}/archive"))
            .acting_as(&s.alpha_user)
            .json(json!({}))
            .await;
        let code = response.status().as_u16();
        assert!(status(code), "POST {url}/archive: expected 403 or 404, got {code}");
    }

    Ok(())
}

#[laravel::test]
async fn a_created_contact_is_owned_by_the_company_it_was_made_in_whatever_was_sent(
    app: Application,
) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@page.test", is_super_admin: true }).await?;

    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({ "owner_company_id": s.beta.id, "active": false }),
        ))
        .await
        .assert_redirect();
    let acme = Partner::query()
        .filter(Partner::name.eq("Acme Trading"))
        .first_or_fail()
        .await?;
    assert_eq!(acme.owner_company_id, s.alpha.id);
    assert!(acme.active, "a new contact is active, whatever was sent");

    app.post("/beta/contacts")
        .acting_as(&admin)
        .json(with_changes(
            contact_form("Bolt Supply"),
            json!({ "owner_company_id": s.alpha.id }),
        ))
        .await
        .assert_redirect();
    let bolts = Partner::query()
        .filter(Partner::name.eq("Bolt Supply"))
        .first_or_fail()
        .await?;
    assert_eq!(bolts.owner_company_id, s.beta.id, "owned by the company it was made in");

    Ok(())
}

// --- Who sees and changes which contact ------------------------------------------------------

#[laravel::test]
async fn a_contact_with_both_roles_opens_with_either_view_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let both = customer_and_supplier(&s.alpha, "Unified Hardware").await?;
    let bolts = supplier(&s.alpha, "Bolt Supply").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@page.test", &["sales_own"]).await?;
    let buyer = member_in(&s.alpha, "Bea Buyer", "bea@page.test", &["purchase_user"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@page.test", &["viewer"]).await?;
    let stock = member_in(&s.alpha, "Ian Inventory", "ian@page.test", &["inventory_manager"]).await?;

    let url = |partner: &Partner| format!("/alpha/contacts/{}", partner.id);
    for user in [&sales, &buyer, &viewer] {
        app.get(url(&both)).acting_as(user).await.assert_ok();
    }
    app.get(url(&acme)).acting_as(&buyer).await.assert_forbidden();
    app.get(url(&bolts)).acting_as(&sales).await.assert_forbidden();
    app.get(url(&bolts)).acting_as(&viewer).await.assert_ok();
    for partner in [&both, &bolts, &acme] {
        app.get(url(partner)).acting_as(&stock).await.assert_forbidden();
    }
    app.get("/alpha/contacts/create")
        .acting_as(&stock)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_viewer_cannot_change_or_archive_a_contact_they_see(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@page.test", &["viewer"]).await?;
    let url = format!("/alpha/contacts/{}", acme.id);

    app.get(&url)
        .acting_as(&viewer)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can.editShared", false)
        .equals("can.hide", false)
        .equals("can.create.customer", false)
        .equals("can.changeOwner", false);
    app.put(&url)
        .acting_as(&viewer)
        .json(contact_edit_form(&acme, json!({ "name": "Renamed" })))
        .await
        .assert_forbidden();
    app.post(format!("{url}/archive"))
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_forbidden();
    app.delete(format!("{url}/archive"))
        .acting_as(&viewer)
        .await
        .assert_forbidden();
    let acme = reload(&acme).await?;
    assert_eq!(acme.name, "Acme Trading");
    assert!(acme.active);

    Ok(())
}

#[laravel::test]
async fn a_sales_manager_cannot_restore_an_archived_supplier_only_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolts = supplier(&s.alpha, "Bolt Supply").await?;
    let mut archived = bolts.clone();
    app::audit::transaction(async || {
        update!(archived { active: false }).await?;
        Ok(())
    })
    .await?;
    // partners:edit, no suppliers:view.
    let sales = member_in(&s.alpha, "Sam Sales", "sam@page.test", &["sales_manager"]).await?;

    app.delete(format!("/alpha/contacts/{}/archive", bolts.id))
        .acting_as(&sales)
        .await
        .assert_forbidden();
    assert!(!reload(&bolts).await?.active);

    Ok(())
}

#[laravel::test]
async fn partners_edit_without_suppliers_create_still_renames_a_both_roles_contact(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let both = customer_and_supplier(&s.alpha, "Unified Hardware").await?;
    // partners:edit and customers:create, no suppliers:create.
    let sales = member_in(&s.alpha, "Sam Sales", "sam@page.test", &["sales_manager"]).await?;
    let url = format!("/alpha/contacts/{}", both.id);

    app.get(&url)
        .acting_as(&sales)
        .await
        .assert_inertia()
        .equals("can.create.supplier", false)
        .equals("can.editShared", true)
        // A supplier too, and sales managers lack suppliers:delete.
        .equals("can.hide", false);
    app.put(&url)
        .acting_as(&sales)
        .json(contact_edit_form(&both, json!({ "name": "Unified Hardware Inc." })))
        .await
        .assert_redirect();
    let saved = reload(&both).await?;
    assert_eq!(saved.name, "Unified Hardware Inc.");
    assert!(saved.is_customer && saved.is_supplier);

    // But may not take the supplier role away.
    app.put(&url)
        .acting_as(&sales)
        .json(contact_edit_form(&saved, json!({ "is_supplier": false })))
        .await
        .assert_forbidden();
    assert!(reload(&both).await?.is_supplier);

    Ok(())
}

#[laravel::test]
async fn turning_off_the_only_role_is_refused_with_the_role_message(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // May create (and so remove) both roles.
    let both = member_in(
        &s.alpha,
        "Bo Both",
        "bo@page.test",
        &["sales_manager", "purchase_manager"],
    )
    .await?;

    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&both)
        .json(contact_edit_form(&acme, json!({ "is_customer": false })))
        .await
        .assert_invalid_messages(&[("is_customer", "Pick Customer, Supplier or both.")]);
    assert!(reload(&acme).await?.is_customer);

    // Swapping roles in one save is fine for someone who holds both create permissions.
    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&both)
        .json(contact_edit_form(
            &acme,
            json!({ "is_customer": false, "is_supplier": true }),
        ))
        .await
        .assert_redirect();
    let acme = reload(&acme).await?;
    assert!(!acme.is_customer && acme.is_supplier);

    Ok(())
}

#[laravel::test]
async fn a_supplier_create_is_refused_before_the_duplicate_check(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    create!(Partner::factory().supplier() {
        name: "Secret Supplier",
        owner_company: &s.alpha,
        email: Some("orders@secret.test"),
    })
    .await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@page.test", &["sales_own"]).await?;

    // A 403, not an error naming the supplier they may not see.
    app.post("/alpha/contacts")
        .acting_as(&sales)
        .json(with_changes(
            contact_form("Probe"),
            json!({ "is_customer": false, "is_supplier": true, "email": "ORDERS@secret.test" }),
        ))
        .await
        .assert_forbidden();

    Ok(())
}

// --- The owner field ------------------------------------------------------------------------

#[laravel::test]
async fn the_owner_field_from_others_is_never_read_and_from_a_super_admin_is_checked(
    app: Application,
) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let url = format!("/alpha/contacts/{}", acme.id);

    // Garbage from someone who may not change it doesn't fail their save.
    app.put(&url)
        .acting_as(&s.alpha_user)
        .json(contact_edit_form(
            &acme,
            json!({ "owner_company_id": "abc", "name": "Acme Corp" }),
        ))
        .await
        .assert_redirect();
    let saved = reload(&acme).await?;
    assert_eq!(saved.name, "Acme Corp");
    assert_eq!(saved.owner_company_id, s.alpha.id);

    let admin = create!(User::factory() { name: "Sam Super", email: "sam@page.test", is_super_admin: true }).await?;
    app.put(&url)
        .acting_as(&admin)
        .json(contact_edit_form(&saved, json!({ "owner_company_id": "abc" })))
        .await
        .assert_invalid(&["owner_company_id"]);

    // A company that is no longer active can't become the owner.
    let mut beta = s.beta.clone();
    app::audit::transaction(async || {
        update!(beta { is_active: false }).await?;
        Ok(())
    })
    .await?;
    app.put(&url)
        .acting_as(&admin)
        .json(contact_edit_form(&saved, json!({ "owner_company_id": s.beta.id })))
        .await
        .assert_invalid(&["owner_company_id"]);
    assert_eq!(reload(&acme).await?.owner_company_id, s.alpha.id);

    // Null keeps it.
    app.put(&url)
        .acting_as(&admin)
        .json(contact_edit_form(&saved, json!({ "owner_company_id": null })))
        .await
        .assert_redirect();
    assert_eq!(reload(&acme).await?.owner_company_id, s.alpha.id);

    Ok(())
}

// --- Tidying and validating what was typed ----------------------------------------------------

#[laravel::test]
async fn a_blank_name_is_refused(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(contact_form("   "))
        .await
        .assert_invalid(&["name"]);
    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .json(contact_edit_form(&acme, json!({ "name": " \t " })))
        .await
        .assert_invalid(&["name"]);
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(contact_form("x"), json!({ "name": null })))
        .await
        .assert_invalid(&["name"]);
    assert_eq!(reload(&acme).await?.name, "Acme Trading");
    assert_eq!(Partner::query().get().await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn an_edit_trims_and_lowercases_the_email_and_clears_blanks(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = create!(Partner::factory().customer() {
        name: "Acme Trading",
        owner_company: &s.alpha,
        phone: Some("123"),
        address: Some("Somewhere"),
        description: Some("Old note"),
    })
    .await?;

    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .json(contact_edit_form(
            &acme,
            json!({ "email": "  Info@Acme.PH  ", "phone": "", "address": "  ", "description": " \n " }),
        ))
        .await
        .assert_redirect();
    let acme = reload(&acme).await?;
    assert_eq!(acme.email.as_deref(), Some("info@acme.ph"));
    assert_eq!(acme.phone, None);
    assert_eq!(acme.address, None);
    assert_eq!(acme.description, None);

    Ok(())
}

#[laravel::test]
async fn the_longest_values_fit_even_in_other_scripts(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;

    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form(&"ñ".repeat(255)),
            json!({
                "phone": "9".repeat(50),
                "address": "é".repeat(1000),
                "description": "é".repeat(2000),
                "email": format!("{}@acme.ph", "a".repeat(60)),
            }),
        ))
        .await
        .assert_redirect();
    let saved = Partner::query().first_or_fail().await?;
    assert_eq!(saved.name.chars().count(), 255);
    assert_eq!(saved.address.as_deref().map(|a| a.chars().count()), Some(1000));
    assert_eq!(saved.description.as_deref().map(|d| d.chars().count()), Some(2000));

    Ok(())
}

#[laravel::test]
async fn wrong_types_are_refused(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;

    for (field, value) in [
        ("name", json!(["Acme"])),
        ("is_customer", json!(["yes"])),
        ("description", json!({ "a": 1 })),
    ] {
        let response = app
            .post("/alpha/contacts")
            .acting_as(&s.alpha_user)
            .json(with_changes(contact_form("Acme Trading"), json!({ field: value })))
            .await;
        let code = response.status().as_u16();
        assert!(code == 422 || code == 400, "{field}: expected 422 or 400, got {code}");
    }
    assert!(Partner::query().first().await?.is_none());

    // Text flags are read as a form would send them, never as "anything non-empty is true".
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({ "is_customer": "false", "is_supplier": "false" }),
        ))
        .await
        .assert_invalid_messages(&[("is_customer", "Pick Customer, Supplier or both.")]);
    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .json(with_changes(
            contact_form("Acme Trading"),
            json!({ "is_customer": "0", "is_supplier": "1" }),
        ))
        .await
        .assert_forbidden();
    assert!(Partner::query().first().await?.is_none());

    Ok(())
}

#[laravel::test]
async fn an_email_clash_on_edit_names_the_active_contact(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    create!(Partner::factory().customer() {
        name: "Acme Trading",
        owner_company: &s.alpha,
        email: Some("sales@acme.ph"),
    })
    .await?;
    let other = customer(&s.beta, "Other Trading").await?;
    let url = format!("/beta/contacts/{}", other.id);

    app.put(&url)
        .acting_as(&s.beta_user)
        .json(contact_edit_form(&other, json!({ "email": " SALES@acme.PH " })))
        .await
        .assert_invalid_messages(&[("email", "Already used by Acme Trading.")]);
    let other = reload(&other).await?;
    assert_eq!(other.email, None);

    Ok(())
}

#[laravel::test]
async fn tampered_active_and_id_fields_are_ignored(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let other = customer(&s.alpha, "Other Trading").await?;

    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .json(contact_edit_form(
            &acme,
            json!({ "active": false, "id": other.id, "name": "Acme Corp" }),
        ))
        .await
        .assert_redirect();
    let acme = reload(&acme).await?;
    assert_eq!(acme.name, "Acme Corp");
    assert!(acme.active, "Archive is its own action");
    assert_eq!(reload(&other).await?.name, "Other Trading");

    Ok(())
}

#[laravel::test]
async fn store_redirects_to_the_new_contact_with_a_toast(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;

    app.post("/alpha/contacts")
        .acting_as(&s.alpha_user)
        .from("/alpha/contacts/create")
        .json(contact_form("Acme Trading"))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("contacts/Form")
        .equals("partner.name", "Acme Trading")
        .flash("toast", "Contact Acme Trading created.");

    Ok(())
}

#[laravel::test]
async fn partners_edit_counts_only_in_the_current_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // Like ana: a sales manager in Alpha, only "own documents" in Beta.
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@page.test", &["sales_manager"]).await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["sales_own"]).await?;
    let url = format!("/beta/contacts/{}", acme.id);

    app.get(&url)
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can.editShared", false);
    app.put(&url)
        .acting_as(&ana)
        .json(contact_edit_form(&acme, json!({ "name": "Renamed" })))
        .await
        .assert_forbidden();
    app.post(format!("{url}/archive"))
        .acting_as(&ana)
        .json(json!({}))
        .await
        .assert_forbidden();
    let acme = reload(&acme).await?;
    assert_eq!(acme.name, "Acme Trading");
    assert!(acme.active);

    Ok(())
}

#[laravel::test]
async fn another_companys_settings_stay_off_this_companys_page_history(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    crate::support::set_terms(&s.beta, &acme, Some(15), None).await?;

    let in_alpha = page_history(&app, &s.alpha_user, format!("/alpha/contacts/{}", acme.id)).await;
    assert!(
        in_alpha.iter().all(|entry| entry["recordType"] != "partner_settings"),
        "Beta's terms never show in Alpha: {in_alpha:?}"
    );
    let in_beta = page_history(&app, &s.beta_user, format!("/beta/contacts/{}", acme.id)).await;
    assert!(
        in_beta.iter().any(|entry| entry["recordType"] == "partner_settings"),
        "but do in Beta: {in_beta:?}"
    );

    Ok(())
}

#[laravel::test]
async fn an_unknown_role_preselects_nothing(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;

    for query in ["?role=admin", "?role=", "?role[]=customer", "?role=CUSTOMER"] {
        app.get(format!("/alpha/contacts/create{query}"))
            .acting_as(&s.alpha_user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("role", Value::Null);
    }

    Ok(())
}

#[laravel::test]
async fn permission_is_refused_before_the_form_is_validated(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolts = supplier(&s.alpha, "Bolt Supply").await?;
    let viewer = member_in(&s.alpha, "Ian Inventory", "ian@page.test", &["inventory_manager"]).await?;
    let sales = member_in(&s.alpha, "Sam Sales", "sam@page.test", &["sales_manager"]).await?;

    // No contact permission at all: a 403, not the form's errors.
    app.post("/alpha/contacts")
        .acting_as(&viewer)
        .json(contact_form(""))
        .await
        .assert_forbidden();
    // A supplier they may not see: a 403 whatever the body holds.
    app.put(format!("/alpha/contacts/{}", bolts.id))
        .acting_as(&sales)
        .json(contact_edit_form(&bolts, json!({ "name": "", "email": "nope" })))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_role_change_is_refused_before_the_duplicate_check(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Partner::factory().supplier() {
        name: "Secret Supplier",
        owner_company: &s.alpha,
        email: Some("orders@secret.test"),
    })
    .await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // partners:edit, no suppliers:view or suppliers:create.
    let sales = member_in(&s.alpha, "Sam Sales", "sam@page.test", &["sales_manager"]).await?;

    // Turning on a role they may not give answers 403, as creating does, without naming anyone.
    app.put(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&sales)
        .json(contact_edit_form(
            &acme,
            json!({ "is_supplier": true, "email": "ORDERS@secret.test" }),
        ))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn archiving_from_beta_is_logged_in_beta_and_listed_for_the_owner(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    app.post(format!("/beta/contacts/{}/archive", acme.id))
        .acting_as(&s.beta_user)
        .json(json!({}))
        .await
        .assert_redirect();

    let archived: Vec<AuditLog> = entries(Partner::RECORD_TYPE, acme.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "partner.archived")
        .collect();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].company_id, Some(s.beta.id));
    assert_eq!(archived[0].owner_company_id, Some(s.alpha.id));
    assert!(!reload(&acme).await?.active);

    Ok(())
}

// --- Who reads a contact's entries elsewhere -------------------------------------------------

/// Alpha's log with entries on a customer (Acme Trading, given terms by Pat Purchaser), a
/// supplier (Bolt Supply, given terms by Pat) and one that is both (Casa Verde).
async fn contact_log(s: &TwoCompanies) -> laravel::Result<()> {
    // Beta's own suppliers and settings rows first, so no settings row shares its id with its
    // contact: an entry found by its record id instead of its subject would point at another
    // contact (with other roles) and show or hide the wrong one.
    for name in ["Zeta Filler", "Eta Filler", "Theta Filler"] {
        let filler = supplier(&s.beta, name).await?;
        crate::support::set_terms(&s.beta, &filler, None, Some(10)).await?;
    }
    // Those move both id counters together, so on a fresh database the two below would still
    // match: add contacts without settings rows until the contacts' counter is past the next two
    // settings rows' ids (the counters start wherever the test database copy left them).
    let next_settings_id = laravel::db::query!(
        "select coalesce(pg_sequence_last_value(pg_get_serial_sequence('company_partners', 'id')::regclass), 0) + 1"
    )
    .scalar::<i64>()
    .await?
    .expect("a sequence value");
    for n in 0.. {
        assert!(n < 1000, "the contacts' counter never got ahead");
        if supplier(&s.beta, &format!("Filler {n}")).await?.id > next_settings_id + 1 {
            break;
        }
    }
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let bolts = supplier(&s.alpha, "Bolt Supply").await?;
    customer_and_supplier(&s.alpha, "Casa Verde").await?;
    let pat = member_in(&s.beta, "Pat Purchaser", "pat@page.test", &[]).await?;
    let nia = member_in(&s.beta, "Nia Noter", "nia@page.test", &[]).await?;
    laravel::context::add_hidden("company_id", s.alpha.id);
    audit::act_as(&pat);
    let acme_terms = crate::support::set_terms(&s.alpha, &acme, Some(30), None).await?;
    let bolt_terms = crate::support::set_terms(&s.alpha, &bolts, None, Some(45)).await?;
    assert!(acme_terms.id != acme.id && bolt_terms.id != bolts.id);
    // Another kind of entry about the supplier (a note, say), by someone with no other entry here.
    audit::act_as(&nia);
    audit::change(
        Record::new("note", 1, "Bolt Supply", Some(s.alpha.id)).on(Partner::RECORD_TYPE, bolts.id),
        "updated",
        "Body",
        None,
        Some("Call before delivery".into()),
    )
    .await?;

    // Every entry about a contact names it as the subject.
    let subjects: Vec<(String, String)> = AuditLog::query()
        .filter(AuditLog::record_type.is_in(vec!["partner", "partner_settings", "note"]))
        .get()
        .await?
        .into_iter()
        .map(|log| (log.record_type, log.subject_type))
        .collect();
    assert!(subjects.iter().all(|(_, subject)| subject == "partner"), "{subjects:?}");
    Ok(())
}

/// The contacts named by Alpha's Audit log page as `user` sees it, and its filter options.
async fn contact_view(app: &Application, user: &User) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let response = app.get("/alpha/settings/audit").acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let strings = |path: &str, key: Option<&str>| -> Vec<String> {
        page.prop(path)
            .and_then(Value::as_array)
            .expect(path)
            .iter()
            .filter_map(|item| key.map_or(Some(item), |key| item.get(key)))
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    };
    let mut labels: Vec<String> = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .expect("rows")
        .iter()
        .filter(|row| {
            ["partner", "partner_settings", "note"]
                .iter()
                .any(|kind| row["recordType"] == *kind)
        })
        .map(|row| row["recordLabel"].as_str().expect("a label").to_owned())
        .collect();
    labels.sort();
    labels.dedup();
    (
        labels,
        strings("recordTypes", None),
        strings("events", None),
        strings("users", Some("label")),
    )
}

/// The contacts named by Alpha's Audit export as `user` may read it.
async fn exported_contacts(user: &User, company: &Company) -> laravel::Result<Vec<String>> {
    let filters: AuditFilters = serde_json::from_value(json!({})).expect("filters");
    let sheet = audit_exports::sheet(company, &filters, Visible::to(user, company).await?).await?;
    let mut labels: Vec<String> = sheet
        .rows
        .iter()
        .filter(|row| matches!(&row[3], Cell::Text(kind) if kind.starts_with("Contact")))
        .filter_map(|row| match &row[4] {
            Cell::Text(label) => Some(label.clone()),
            _ => None,
        })
        .collect();
    labels.sort();
    labels.dedup();
    Ok(labels)
}

#[laravel::test]
async fn the_audit_log_shows_contact_entries_only_to_who_may_see_the_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = member_in(&s.alpha, "Ada Admin", "ada@page.test", &["settings_admin"]).await?;
    let sales = member_in(
        &s.alpha,
        "Sam Sales",
        "sam@page.test",
        &["settings_admin", "sales_manager"],
    )
    .await?;
    let buyer = member_in(
        &s.alpha,
        "Bea Buyer",
        "bea@page.test",
        &["settings_admin", "purchase_manager"],
    )
    .await?;
    contact_log(&s).await?;

    // No contact permission: no contact entries, no contact filters, and nobody listed only for them.
    let (labels, record_types, events, users) = contact_view(&app, &admin).await;
    assert!(labels.is_empty(), "{labels:?}");
    assert!(
        !record_types.iter().any(|kind| kind.starts_with("partner")),
        "{record_types:?}"
    );
    assert!(!events.iter().any(|event| event.starts_with("partner.")), "{events:?}");
    assert!(!users.contains(&"Pat Purchaser".to_owned()), "{users:?}");
    assert!(!users.contains(&"Nia Noter".to_owned()), "{users:?}");
    assert!(exported_contacts(&admin, &s.alpha).await?.is_empty());

    // customers:view only: the customer and the one that is both, never the supplier-only one.
    let (labels, record_types, events, users) = contact_view(&app, &sales).await;
    assert_eq!(labels, ["Acme Trading", "Casa Verde"]);
    assert!(record_types.contains(&"partner".to_owned()) && record_types.contains(&"partner_settings".to_owned()));
    assert!(events.contains(&"partner.archived".to_owned()));
    assert!(users.contains(&"Pat Purchaser".to_owned()));
    assert!(
        !users.contains(&"Nia Noter".to_owned()),
        "only her note on a supplier: {users:?}"
    );
    assert_eq!(
        exported_contacts(&sales, &s.alpha).await?,
        ["Acme Trading", "Casa Verde"]
    );

    // suppliers:view only: the other way round, the note included.
    let (labels, _, _, users) = contact_view(&app, &buyer).await;
    assert_eq!(labels, ["Bolt Supply", "Casa Verde"]);
    assert!(users.contains(&"Nia Noter".to_owned()), "{users:?}");

    // A super admin sees every contact's entries.
    let root = create!(User::factory() { name: "Sue Super", email: "sue@super.test", is_super_admin: true }).await?;
    let (labels, record_types, _, users) = contact_view(&app, &root).await;
    assert_eq!(labels, ["Acme Trading", "Bolt Supply", "Casa Verde"]);
    assert!(record_types.contains(&"partner".to_owned()));
    assert!(users.contains(&"Nia Noter".to_owned()) && users.contains(&"Pat Purchaser".to_owned()));
    assert_eq!(
        exported_contacts(&buyer, &s.alpha).await?,
        ["Bolt Supply", "Casa Verde"]
    );

    // Everything, for a filter on the record type too.
    let filters: AuditFilters = serde_json::from_value(json!({ "record_type": "partner_settings" })).expect("filters");
    let all = audit_exports::sheet(&s.alpha, &filters, Visible::ALL).await?;
    assert_eq!(all.rows.len(), 2);
    let only_customers = Visible {
        contacts: ViewableRoles {
            customers: true,
            suppliers: false,
        },
        ..Visible::ALL
    };
    assert_eq!(
        audit_exports::sheet(&s.alpha, &filters, only_customers)
            .await?
            .rows
            .len(),
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_duplicate_the_user_may_not_see_is_not_named(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Partner::factory().supplier() {
        name: "Secret Supplier",
        owner_company: &s.alpha,
        email: Some("orders@secret.test"),
    })
    .await?;
    // customers:create and customers:view, no suppliers:view.
    let sales = member_in(&s.alpha, "Sam Sales", "sam@page.test", &["sales_manager"]).await?;
    let both = member_in(
        &s.alpha,
        "Pia Both",
        "pia@page.test",
        &["sales_manager", "purchase_manager"],
    )
    .await?;

    app.post("/alpha/contacts")
        .acting_as(&sales)
        .json(with_changes(
            contact_form("New Customer"),
            json!({ "email": "ORDERS@secret.test" }),
        ))
        .await
        .assert_invalid_messages(&[("email", "Already used by another contact.")]);
    app.post("/alpha/contacts")
        .acting_as(&both)
        .json(with_changes(
            contact_form("New Customer"),
            json!({ "email": "orders@secret.test" }),
        ))
        .await
        .assert_invalid_messages(&[("email", "Already used by Secret Supplier.")]);
    assert_eq!(Partner::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn another_companys_notes_and_terms_never_reach_this_companys_page(app: Application) -> laravel::Result<()> {
    let s = sales_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    create!(CompanyPartner {
        company_id: s.beta.id,
        partner_id: acme.id,
        customer_payment_days: Some(90),
        notes: Some("Beta only: pays late"),
    })
    .await?;

    let response = app
        .get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(
        page.prop("settings").cloned(),
        Some(json!({
            "active": true,
            "customerPaymentDays": null,
            "supplierPaymentDays": null,
            "notes": null,
            "pricelist": null,
        }))
    );
    let partner = page.prop("partner").expect("the contact");
    assert!(!partner.to_string().contains("pays late"), "{partner}");
    let keys: Vec<&String> = partner.as_object().expect("an object").keys().collect();
    assert!(
        keys.iter()
            .all(|key| !key.contains("Payment") && !key.contains("notes")),
        "no settings in the shared details: {keys:?}"
    );

    Ok(())
}

#[laravel::test]
async fn payment_terms_of_zero_days_read_due_at_once(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    crate::support::set_terms(&s.alpha, &acme, Some(0), None).await?;
    crate::support::set_terms(&s.alpha, &acme, Some(1), None).await?;

    let logs = AuditLog::query()
        .filter(AuditLog::record_type.eq(CompanyPartner::RECORD_TYPE) & AuditLog::subject_id.eq(acme.id))
        .order_by(AuditLog::id)
        .get()
        .await?;
    let changes: Vec<(Option<String>, Option<String>)> = logs
        .iter()
        .flat_map(|log| log.changes.0.iter())
        .filter(|change| change.field == "Customer payment terms")
        .map(|change| (change.old.clone(), change.new.clone()))
        .collect();
    assert_eq!(
        changes,
        [
            (None, Some("Due at once".to_owned())),
            (Some("Due at once".to_owned()), Some("1 day".to_owned())),
        ]
    );

    Ok(())
}

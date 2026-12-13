//! Sprint 17 slice B4: a customer's pricelist in each company, on the contact's company settings.
//! Picked from the active pricelists in the company's currency, with `customers:edit`, only while
//! the contact is a customer; checked again under the contact's lock; logged on the contact's
//! settings; kept by saves that don't send it.

use crate::support::{
    TwoCompanies, assert_cannot_reach, customer, customer_and_supplier, entries, member_in, override_access,
    page_history, pricelist, rule, set_customer_pricelist, supplier, two_companies,
};
use app::access::Permission;
use app::audit;
use app::models::{Company, CompanyPartner, Partner, Pricelist, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn settings_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}/settings", company.code, partner.id)
}

fn page_url(company: &Company, partner: &Partner) -> String {
    format!("/{}/contacts/{}", company.code, partner.id)
}

async fn pricelist_of(company: &Company, partner: &Partner) -> laravel::Result<Option<i64>> {
    Ok(CompanyPartner::for_company(company.id, partner.id)
        .await?
        .and_then(|row| row.pricelist_id))
}

/// A member of `company` who edits customers there (Sales: Own documents).
async fn customer_editor(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    member_in(company, name, email, &["sales_own"]).await
}

async fn archive(list: &Pricelist) -> laravel::Result<()> {
    let mut list = list.clone();
    audit::transaction(async || {
        update!(list { active: false }).await?;
        Ok(())
    })
    .await
}

/// Alpha's "Wholesale" pricelist in PHP, 10% off everything, and Alpha's customer Acme Trading.
async fn wholesale_and_acme(s: &TwoCompanies) -> laravel::Result<(Pricelist, Partner)> {
    let list = pricelist(&s.alpha, "PHP", vec![rule(None).discount("10")]).await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    Ok((list, acme))
}

// --- Picking it ------------------------------------------------------------------------------

#[laravel::test]
async fn beta_gives_its_customer_a_pricelist_alpha_made(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .from(&page_url(&s.beta, &acme))
        .json(json!({ "pricelist_id": list.id }))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .equals("settings.pricelist.id", list.id)
        .equals("settings.pricelist.name", "Wholesale")
        .equals("settings.pricelist.active", true)
        .flash("toast", "Beta settings for Acme Trading saved.");

    assert_eq!(pricelist_of(&s.beta, &acme).await?, Some(list.id));
    // Alpha's settings never change.
    assert!(CompanyPartner::for_company(s.alpha.id, acme.id).await?.is_none());
    // Beta now uses Alpha's pricelist: the "also uses" confirm will name it.
    let used_by: Vec<String> = list
        .used_by_companies(s.alpha.id)
        .await?
        .into_iter()
        .map(|company| company.name)
        .collect();
    assert_eq!(used_by, ["Beta"]);
    assert!(list.is_in_use().await?);

    Ok(())
}

#[laravel::test]
async fn the_options_are_the_active_pricelists_in_the_companys_currency(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (wholesale, acme) = wholesale_and_acme(&s).await?;
    let dollars = pricelist(&s.alpha, "USD", vec![]).await?;
    let old = pricelist(&s.beta, "PHP", vec![]).await?;
    archive(&old).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    let page = app.get(page_url(&s.beta, &acme)).acting_as(&bea).await;
    let page = page.assert_ok().assert_inertia();
    let options = page.prop("pricelistOptions").and_then(Value::as_array).cloned();
    let ids: Vec<i64> = options
        .unwrap_or_default()
        .iter()
        .filter_map(|option| option["id"].as_i64())
        .collect();
    assert_eq!(ids, [wholesale.id]);
    assert!(!ids.contains(&dollars.id) && !ids.contains(&old.id));

    Ok(())
}

#[laravel::test]
async fn a_pricelist_in_another_currency_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let dollars = pricelist(&s.alpha, "USD", vec![rule(None).discount("10")]).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": dollars.id }))
        .await
        .assert_invalid(&["pricelist_id"])
        .assert_invalid_messages(&[("pricelist_id", "Wholesale is in USD, and Beta works in PHP.")]);
    assert_eq!(pricelist_of(&s.beta, &acme).await?, None);

    Ok(())
}

#[laravel::test]
async fn an_archived_pricelist_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;
    // The page offered it; it was archived before Save.
    app.get(page_url(&s.beta, &acme)).acting_as(&bea).await.assert_ok();
    archive(&list).await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": list.id }))
        .await
        .assert_invalid_messages(&[("pricelist_id", "Wholesale is archived.")]);
    assert_eq!(pricelist_of(&s.beta, &acme).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_wrong_id_is_a_field_error_never_a_500(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    for id in [json!(999_999_999), json!(-1), json!("abc"), json!(1.5), json!([1])] {
        app.put(settings_url(&s.beta, &acme))
            .acting_as(&bea)
            .json(json!({ "pricelist_id": id }))
            .await
            .assert_invalid(&["pricelist_id"]);
    }
    assert!(CompanyPartner::for_company(s.beta.id, acme.id).await?.is_none());

    // From the page, the error comes back under the settings form's name.
    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .from(&page_url(&s.beta, &acme))
        .form([("pricelist_id", "999999999")])
        .await
        .assert_invalid_in("settings", &["pricelist_id"]);

    Ok(())
}

#[laravel::test]
async fn clearing_it_goes_back_to_the_companys_own_prices(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    set_customer_pricelist(&s.beta, &acme, Some(&list)).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, None);
    assert!(!list.is_in_use().await?);

    Ok(())
}

// --- Who may, and on which contact -----------------------------------------------------------

#[laravel::test]
async fn without_customers_edit_sending_a_pricelist_is_refused(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    // Edits supplier terms and sees customers, but doesn't edit them.
    let buyer = member_in(&s.beta, "Bob Buyer", "bob@buyer.test", &["purchase_user"]).await?;
    override_access(&s.beta, &buyer, &[(Permission::CustomersView, true)]).await?;

    app.put(settings_url(&s.beta, &apex))
        .acting_as(&buyer)
        .json(json!({ "pricelist_id": list.id, "supplier_payment_days": 30 }))
        .await
        .assert_forbidden();
    // A bad value is refused the same way, before any field error.
    app.put(settings_url(&s.beta, &apex))
        .acting_as(&buyer)
        .json(json!({ "pricelist_id": "abc" }))
        .await
        .assert_forbidden();
    assert!(CompanyPartner::for_company(s.beta.id, apex.id).await?.is_none());

    // Their own save without it goes on, and the page offers them nothing but shows the name.
    set_customer_pricelist(&s.beta, &apex, Some(&list)).await?;
    app.put(settings_url(&s.beta, &apex))
        .acting_as(&buyer)
        .json(json!({ "supplier_payment_days": 30 }))
        .await
        .assert_redirect();
    let row = CompanyPartner::for_company(s.beta.id, apex.id).await?.expect("a row");
    assert_eq!((row.supplier_payment_days, row.pricelist_id), (Some(30), Some(list.id)));
    let page = app.get(page_url(&s.beta, &apex)).acting_as(&buyer).await;
    page.assert_ok()
        .assert_inertia()
        .equals("pricelistOptions", json!([]))
        .equals("settings.pricelist.name", "Wholesale");

    Ok(())
}

#[laravel::test]
async fn with_customers_edit_it_is_allowed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    let allowed = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;
    // The same groups with `customers:edit` taken away: no settings to edit at all.
    let denied = customer_editor(&s.beta, "Dee Denied", "dee@denied.test").await?;
    override_access(&s.beta, &denied, &[(Permission::CustomersEdit, false)]).await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&denied)
        .json(json!({ "pricelist_id": list.id }))
        .await
        .assert_forbidden();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, None);

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&allowed)
        .json(json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, Some(list.id));

    Ok(())
}

#[laravel::test]
async fn a_supplier_only_contact_gets_no_pricelist(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    let steel = supplier(&s.alpha, "Steel Works").await?;
    let both = member_in(&s.beta, "Bo Both", "bo@both.test", &["sales_own", "purchase_user"]).await?;

    app.put(settings_url(&s.beta, &steel))
        .acting_as(&both)
        .json(json!({ "pricelist_id": list.id }))
        .await
        .assert_invalid_messages(&[("pricelist_id", "Steel Works isn't a customer, so it has no pricelist.")]);
    assert!(CompanyPartner::for_company(s.beta.id, steel.id).await?.is_none());

    let page = app.get(page_url(&s.beta, &steel)).acting_as(&both).await;
    page.assert_ok()
        .assert_inertia()
        .equals("pricelistOptions", json!([]))
        .equals("settings.pricelist", Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_contact_that_stops_being_a_customer_keeps_the_stored_pricelist(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_customer_pricelist(&s.beta, &apex, Some(&list)).await?;
    let mut shared = apex.clone();
    audit::transaction(async || {
        update!(shared { is_customer: false }).await?;
        Ok(())
    })
    .await?;
    let both = member_in(&s.beta, "Bo Both", "bo@both.test", &["sales_own", "purchase_user"]).await?;

    // Hidden on the page, offered nothing, a notes save keeps it, and setting one is refused.
    let page = app.get(page_url(&s.beta, &apex)).acting_as(&both).await;
    page.assert_ok()
        .assert_inertia()
        .equals("settings.pricelist", Value::Null)
        .equals("pricelistOptions", json!([]));
    app.put(settings_url(&s.beta, &apex))
        .acting_as(&both)
        .json(json!({ "notes": "Buys from us again in March." }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &apex).await?, Some(list.id));
    let other = pricelist(&s.alpha, "PHP", vec![]).await?;
    app.put(settings_url(&s.beta, &apex))
        .acting_as(&both)
        .json(json!({ "pricelist_id": other.id }))
        .await
        .assert_invalid_messages(&[("pricelist_id", "Apex Steel isn't a customer, so it has no pricelist.")]);
    assert_eq!(pricelist_of(&s.beta, &apex).await?, Some(list.id));

    // Clearing it is allowed, so the owner can delete the pricelist.
    app.put(settings_url(&s.beta, &apex))
        .acting_as(&both)
        .json(json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &apex).await?, None);
    assert!(!list.is_in_use().await?);

    Ok(())
}

// --- Saves that don't send it ----------------------------------------------------------------

#[laravel::test]
async fn a_notes_only_save_keeps_the_pricelist(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    set_customer_pricelist(&s.beta, &acme, Some(&list)).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "notes": "Call before delivery." }))
        .await
        .assert_redirect();
    let row = CompanyPartner::for_company(s.beta.id, acme.id).await?.expect("a row");
    assert_eq!(row.pricelist_id, Some(list.id));
    assert_eq!(row.notes.as_deref(), Some("Call before delivery."));

    Ok(())
}

#[laravel::test]
async fn a_pricelist_archived_after_it_was_given_stays_until_changed(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    set_customer_pricelist(&s.beta, &acme, Some(&list)).await?;
    archive(&list).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    // The page still names it, as archived, and doesn't offer it.
    let page = app.get(page_url(&s.beta, &acme)).acting_as(&bea).await;
    page.assert_ok()
        .assert_inertia()
        .equals("settings.pricelist.name", "Wholesale")
        .equals("settings.pricelist.active", false)
        .equals("pricelistOptions", json!([]));

    // Sending the stored id again is no change, so nothing is refused; clearing it works.
    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": list.id, "customer_payment_days": 15 }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, Some(list.id));
    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, None);

    Ok(())
}

// --- History and isolation -------------------------------------------------------------------

#[laravel::test]
async fn the_change_is_logged_on_the_contacts_settings(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;
    // Sees the contact's History in Alpha, without seeing Beta's settings.
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@sales.test").await?;

    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": null }))
        .await
        .assert_redirect();

    let row = CompanyPartner::for_company(s.beta.id, acme.id).await?.expect("a row");
    let logged: Vec<(String, Option<String>, Option<String>)> = entries(CompanyPartner::RECORD_TYPE, row.id)
        .await?
        .iter()
        .flat_map(|log| log.changes.0.clone())
        .map(|change| (change.field, change.old, change.new))
        .collect();
    assert_eq!(
        logged,
        [
            ("Pricelist".to_owned(), None, Some("Wholesale".to_owned())),
            ("Pricelist".to_owned(), Some("Wholesale".to_owned()), None),
        ]
    );
    let logs = entries(CompanyPartner::RECORD_TYPE, row.id).await?;
    assert!(logs.iter().all(|log| log.company_id == Some(s.beta.id)));

    // On Beta's contact page; never on Alpha's.
    let beta_history = page_history(&app, &bea, page_url(&s.beta, &acme)).await;
    let text = serde_json::to_string(&beta_history).expect("json");
    assert!(text.contains("Pricelist") && text.contains("Wholesale"), "{text}");
    let alpha_history = page_history(&app, &ada, page_url(&s.alpha, &acme)).await;
    let text = serde_json::to_string(&alpha_history).expect("json");
    assert!(!text.contains("Pricelist"), "{text}");

    // The name shows without `pricelists:view` too (decided 2026-12-13): a Purchase user who sees
    // customers.
    let buyer = member_in(&s.beta, "Bob Buyer", "bob@buyer.test", &["purchase_user"]).await?;
    override_access(
        &s.beta,
        &buyer,
        &[(Permission::CustomersView, true), (Permission::PricelistsView, false)],
    )
    .await?;
    let buyer_history = page_history(&app, &buyer, page_url(&s.beta, &acme)).await;
    let text = serde_json::to_string(&buyer_history).expect("json");
    assert!(text.contains("Pricelist") && text.contains("Wholesale"), "{text}");

    Ok(())
}

#[laravel::test]
async fn another_companys_member_cannot_set_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let (list, acme) = wholesale_and_acme(&s).await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@sales.test").await?;
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@sales.test").await?;

    // Bea is no member of Alpha.
    app.put(settings_url(&s.alpha, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": null }))
        .await
        .assert_forbidden();
    assert_cannot_reach(&app, &bea, &page_url(&s.alpha, &acme)).await;
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, Some(list.id));

    // Beta's own change never touches Alpha's row.
    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    app.put(settings_url(&s.beta, &acme))
        .acting_as(&bea)
        .json(json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, Some(list.id));
    let page = app.get(page_url(&s.alpha, &acme)).acting_as(&ada).await;
    page.assert_ok()
        .assert_inertia()
        .equals("settings.pricelist.id", list.id);

    Ok(())
}

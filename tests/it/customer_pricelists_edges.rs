//! Sprint 17 slice B4, edge cases: another company's pricelist, re-sending a stored id, clearing
//! and setting again, saves without the pricelist, the options' order, isolation of the props
//! between companies, the super admin path, used-by after clearing, history of no-op and failed
//! saves, and bad JSON types.

use crate::support::{
    TwoCompanies, customer, customer_and_supplier, entries, member_in, override_access, page_history, pricelist, rule,
    set_customer_pricelist, two_companies, use_currency,
};
use app::access::Permission;
use app::audit;
use app::models::{Company, CompanyPartner, Partner, Pricelist, User};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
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

async fn customer_editor(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    member_in(company, name, email, &["sales_own"]).await
}

/// A pricelist owned by `owner` in `currency`, named `name`.
async fn named(owner: &Company, currency: &str, name: &str) -> laravel::Result<Pricelist> {
    let mut list = pricelist(owner, currency, vec![rule(None).discount("5")]).await?;
    audit::transaction(async || {
        update!(list { name: name }).await?;
        Ok(())
    })
    .await?;
    Ok(list)
}

async fn archive(list: &Pricelist) -> laravel::Result<()> {
    let mut list = list.clone();
    audit::transaction(async || {
        update!(list { active: false }).await?;
        Ok(())
    })
    .await
}

/// The ids and names of `pricelistOptions` on the contact page, in order.
async fn options(app: &Application, user: &User, company: &Company, partner: &Partner) -> Vec<(i64, String)> {
    let response = app.get(page_url(company, partner)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("pricelistOptions")
        .and_then(Value::as_array)
        .cloned()
        .expect("options")
        .iter()
        .map(|option| {
            (
                option["id"].as_i64().expect("an id"),
                option["name"].as_str().expect("a name").to_owned(),
            )
        })
        .collect()
}

async fn chosen(app: &Application, user: &User, company: &Company, partner: &Partner) -> Value {
    let response = app.get(page_url(company, partner)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("settings.pricelist").cloned().unwrap_or(Value::Null)
}

/// Every Pricelist change logged on the company's settings row for the contact, as (old, new).
async fn pricelist_changes(company: &Company, partner: &Partner) -> Vec<(Option<String>, Option<String>)> {
    let Some(row) = CompanyPartner::for_company(company.id, partner.id)
        .await
        .expect("a row")
    else {
        return Vec::new();
    };
    entries(CompanyPartner::RECORD_TYPE, row.id)
        .await
        .expect("entries")
        .iter()
        .flat_map(|log| log.changes.0.clone())
        .filter(|change| change.field == "Pricelist")
        .map(|change| (change.old, change.new))
        .collect()
}

async fn entry_count(company: &Company, partner: &Partner) -> usize {
    match CompanyPartner::for_company(company.id, partner.id)
        .await
        .expect("a row")
    {
        Some(row) => entries(CompanyPartner::RECORD_TYPE, row.id)
            .await
            .expect("entries")
            .len(),
        None => 0,
    }
}

async fn save(app: &Application, user: &User, company: &Company, partner: &Partner, body: Value) -> TestResponse {
    app.put(settings_url(company, partner)).acting_as(user).json(body).await
}

// --- Another company's pricelist ------------------------------------------------------------------

#[laravel::test]
async fn alpha_gives_its_customer_a_pricelist_beta_made_in_the_same_currency(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let betas = named(&s.beta, "PHP", "Beta retail").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;

    assert_eq!(
        options(&app, &ada, &s.alpha, &acme).await,
        [(betas.id, "Beta retail".to_owned())]
    );
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": betas.id }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, Some(betas.id));
    // Beta (the owner) sees Alpha among its users; Alpha's own call names nobody else.
    let used_by: Vec<String> = betas
        .used_by_companies(s.beta.id)
        .await?
        .into_iter()
        .map(|company| company.name)
        .collect();
    assert_eq!(used_by, ["Alpha"]);
    assert!(betas.used_by_companies(s.alpha.id).await?.is_empty());
    assert_eq!(
        pricelist_changes(&s.alpha, &acme).await,
        [(None, Some("Beta retail".to_owned()))]
    );

    Ok(())
}

// --- Re-sending, clearing, setting again ------------------------------------------------------------

#[laravel::test]
async fn the_same_id_resent_after_it_was_archived_is_kept_and_logs_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    archive(&list).await?;
    let before = entry_count(&s.alpha, &acme).await;

    // Re-sent alone: no change, no entry.
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, Some(list.id));
    assert_eq!(
        entry_count(&s.alpha, &acme).await,
        before,
        "a no-op save writes nothing"
    );

    // Even once Alpha moved to another currency.
    use_currency(&s.alpha, "USD").await?;
    save(
        &app,
        &ada,
        &s.alpha,
        &acme,
        json!({ "pricelist_id": list.id, "notes": "Kept" }),
    )
    .await
    .assert_redirect();
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, Some(list.id));
    let shown = chosen(&app, &ada, &s.alpha, &acme).await;
    assert_eq!(shown["active"], false);
    assert_eq!(shown["currency"], "PHP");
    assert_eq!(pricelist_changes(&s.alpha, &acme).await.len(), 1);

    Ok(())
}

#[laravel::test]
async fn clearing_then_setting_again_logs_each_change(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let wholesale = named(&s.alpha, "PHP", "Wholesale").await?;
    let retail = named(&s.alpha, "PHP", "Retail").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;

    for body in [
        json!({ "pricelist_id": wholesale.id }),
        json!({ "pricelist_id": null }),
        json!({ "pricelist_id": null }),
        json!({ "pricelist_id": wholesale.id }),
        json!({ "pricelist_id": retail.id }),
    ] {
        save(&app, &ada, &s.alpha, &acme, body).await.assert_redirect();
    }
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, Some(retail.id));
    assert_eq!(
        pricelist_changes(&s.alpha, &acme).await,
        [
            (None, Some("Wholesale".to_owned())),
            (Some("Wholesale".to_owned()), None),
            (None, Some("Wholesale".to_owned())),
            (Some("Wholesale".to_owned()), Some("Retail".to_owned())),
        ]
    );
    assert!(!wholesale.is_in_use().await?);
    assert!(retail.is_in_use().await?);
    // Clearing a contact with no row writes no row and no entry.
    let other = customer(&s.alpha, "Other Trading").await?;
    save(&app, &ada, &s.alpha, &other, json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert!(CompanyPartner::for_company(s.alpha.id, other.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_failed_save_writes_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let dollars = named(&s.alpha, "USD", "Dollars").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;
    save(
        &app,
        &ada,
        &s.alpha,
        &acme,
        json!({ "pricelist_id": list.id, "notes": "First" }),
    )
    .await
    .assert_redirect();
    let before = entry_count(&s.alpha, &acme).await;

    // A bad pricelist with a good note: nothing of it is saved.
    save(
        &app,
        &ada,
        &s.alpha,
        &acme,
        json!({ "pricelist_id": dollars.id, "notes": "Second" }),
    )
    .await
    .assert_invalid(&["pricelist_id"]);
    // Bad terms with a good pricelist: the same.
    let retail = named(&s.alpha, "PHP", "Retail").await?;
    save(
        &app,
        &ada,
        &s.alpha,
        &acme,
        json!({ "pricelist_id": retail.id, "customer_payment_days": 999 }),
    )
    .await
    .assert_invalid(&["customer_payment_days"]);
    let row = CompanyPartner::for_company(s.alpha.id, acme.id).await?.expect("a row");
    assert_eq!(row.pricelist_id, Some(list.id));
    assert_eq!(row.notes.as_deref(), Some("First"));
    assert_eq!(entry_count(&s.alpha, &acme).await, before);

    Ok(())
}

// --- Saves without the pricelist ----------------------------------------------------------------------

#[laravel::test]
async fn a_supplier_only_editors_terms_save_never_403s(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;
    set_customer_pricelist(&s.alpha, &apex, Some(&list)).await?;
    // Edits suppliers, sees customers, never edits them.
    let buyer = member_in(&s.alpha, "Bob Buyer", "bob@cp-edges.test", &["purchase_user"]).await?;
    override_access(&s.alpha, &buyer, &[(Permission::CustomersView, true)]).await?;

    // What the page sends: only the fields that changed.
    for body in [
        json!({ "supplier_payment_days": 30 }),
        json!({ "notes": "Ships on Mondays" }),
        json!({ "supplier_payment_days": null, "notes": null }),
        json!({}),
    ] {
        save(&app, &buyer, &s.alpha, &apex, body.clone())
            .await
            .assert_redirect();
    }
    assert_eq!(pricelist_of(&s.alpha, &apex).await?, Some(list.id));
    // A customer's terms from them are ignored, not refused.
    save(&app, &buyer, &s.alpha, &apex, json!({ "customer_payment_days": 15 }))
        .await
        .assert_redirect();
    let row = CompanyPartner::for_company(s.alpha.id, apex.id).await?.expect("a row");
    assert_eq!(row.customer_payment_days, None);
    // They see the name, get no options, and their History shows the pricelist.
    assert_eq!(chosen(&app, &buyer, &s.alpha, &apex).await["name"], "Wholesale");
    assert!(options(&app, &buyer, &s.alpha, &apex).await.is_empty());

    // Only sending the pricelist is refused, the stored id and clearing too.
    for body in [json!({ "pricelist_id": list.id }), json!({ "pricelist_id": null })] {
        save(&app, &buyer, &s.alpha, &apex, body).await.assert_forbidden();
    }
    assert_eq!(pricelist_of(&s.alpha, &apex).await?, Some(list.id));

    Ok(())
}

// --- The options --------------------------------------------------------------------------------------

#[laravel::test]
async fn the_options_are_sorted_by_name_and_leave_out_archived_ones(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let zulu = named(&s.alpha, "PHP", "Zulu").await?;
    let alpha_list = named(&s.beta, "PHP", "Alpha deals").await?;
    let mid = named(&s.alpha, "PHP", "Mid").await?;
    let twin = named(&s.alpha, "PHP", "Mid").await?;
    let old = named(&s.alpha, "PHP", "Archived deals").await?;
    archive(&old).await?;
    let _usd = named(&s.alpha, "USD", "Dollar deals").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;

    assert_eq!(
        options(&app, &ada, &s.alpha, &acme).await,
        [
            (alpha_list.id, "Alpha deals".to_owned()),
            (mid.id, "Mid".to_owned()),
            (twin.id, "Mid".to_owned()),
            (zulu.id, "Zulu".to_owned()),
        ]
    );
    // Options carry only an id and a name.
    let response = app.get(page_url(&s.alpha, &acme)).acting_as(&ada).await;
    let page = response.assert_ok().assert_inertia();
    let first = page.prop("pricelistOptions").expect("options")[0].clone();
    let keys: Vec<&String> = first.as_object().expect("an object").keys().collect();
    assert_eq!(keys, ["id", "name"]);
    // The new contact page offers none.
    let response = app.get("/alpha/contacts/create").acting_as(&ada).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("pricelistOptions").cloned(), Some(json!([])));

    Ok(())
}

// --- Isolation ----------------------------------------------------------------------------------------

#[laravel::test]
async fn each_company_sees_only_its_own_choice_and_its_currencys_options(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    use_currency(&s.beta, "USD").await?;
    let pesos = named(&s.alpha, "PHP", "Pesos").await?;
    let dollars = named(&s.beta, "USD", "Dollars").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@cp-edges.test").await?;

    assert_eq!(
        options(&app, &ada, &s.alpha, &acme).await,
        [(pesos.id, "Pesos".to_owned())]
    );
    assert_eq!(
        options(&app, &bea, &s.beta, &acme).await,
        [(dollars.id, "Dollars".to_owned())]
    );
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": pesos.id }))
        .await
        .assert_redirect();
    // Beta can't take Alpha's peso pricelist; Alpha can't take Beta's dollars.
    save(&app, &bea, &s.beta, &acme, json!({ "pricelist_id": pesos.id }))
        .await
        .assert_invalid(&["pricelist_id"]);
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": dollars.id }))
        .await
        .assert_invalid(&["pricelist_id"]);
    save(&app, &bea, &s.beta, &acme, json!({ "pricelist_id": dollars.id }))
        .await
        .assert_redirect();

    assert_eq!(chosen(&app, &ada, &s.alpha, &acme).await["name"], "Pesos");
    assert_eq!(chosen(&app, &bea, &s.beta, &acme).await["name"], "Dollars");
    // Neither page carries the other's choice or the other's History line.
    let alpha_page = app.get(page_url(&s.alpha, &acme)).acting_as(&ada).await;
    assert!(!alpha_page.text().contains("Dollars"));
    let beta_page = app.get(page_url(&s.beta, &acme)).acting_as(&bea).await;
    assert!(!beta_page.text().contains("Pesos"));
    let text = serde_json::to_string(&page_history(&app, &ada, page_url(&s.alpha, &acme)).await).expect("json");
    assert!(!text.contains("Dollars"), "{text}");
    let text = serde_json::to_string(&page_history(&app, &bea, page_url(&s.beta, &acme)).await).expect("json");
    assert!(!text.contains("Pesos"), "{text}");

    // Ada can't reach Beta's settings save.
    save(&app, &ada, &s.beta, &acme, json!({ "pricelist_id": null }))
        .await
        .assert_forbidden();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, Some(dollars.id));

    Ok(())
}

// --- Super admin ----------------------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_gives_and_clears_a_pricelist_with_the_same_checks(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let dollars = named(&s.alpha, "USD", "Dollars").await?;
    let old = named(&s.alpha, "PHP", "Old").await?;
    archive(&old).await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let sam = create!(User::factory() { name: "Sam Super", email: "sam@cp-edges.test", is_super_admin: true }).await?;

    assert_eq!(
        options(&app, &sam, &s.beta, &acme).await,
        [(list.id, "Wholesale".to_owned())]
    );
    save(&app, &sam, &s.beta, &acme, json!({ "pricelist_id": dollars.id }))
        .await
        .assert_invalid(&["pricelist_id"]);
    save(&app, &sam, &s.beta, &acme, json!({ "pricelist_id": old.id }))
        .await
        .assert_invalid(&["pricelist_id"]);
    save(&app, &sam, &s.beta, &acme, json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, Some(list.id));
    let row = CompanyPartner::for_company(s.beta.id, acme.id).await?.expect("a row");
    let logged = entries(CompanyPartner::RECORD_TYPE, row.id).await?;
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].user_id, Some(sam.id));
    assert_eq!(logged[0].company_id, Some(s.beta.id));

    save(&app, &sam, &s.beta, &acme, json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.beta, &acme).await?, None);

    Ok(())
}

// --- Used by ----------------------------------------------------------------------------------------------

#[laravel::test]
async fn used_by_forgets_a_company_once_it_clears_every_customer(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let apex = customer(&s.alpha, "Apex Trading").await?;
    let bea = customer_editor(&s.beta, "Bea Sales", "bea@cp-edges.test").await?;
    for partner in [&acme, &apex] {
        save(&app, &bea, &s.beta, partner, json!({ "pricelist_id": list.id }))
            .await
            .assert_redirect();
    }
    let names = |companies: Vec<Company>| companies.into_iter().map(|c| c.name).collect::<Vec<_>>();
    assert_eq!(names(list.used_by_companies(s.alpha.id).await?), ["Beta"]);

    // One customer cleared: Beta still uses it.
    save(&app, &bea, &s.beta, &acme, json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert_eq!(names(list.used_by_companies(s.alpha.id).await?), ["Beta"]);
    assert!(list.is_in_use().await?);

    save(&app, &bea, &s.beta, &apex, json!({ "pricelist_id": null }))
        .await
        .assert_redirect();
    assert!(list.used_by_companies(s.alpha.id).await?.is_empty());
    assert!(!list.is_in_use().await?);

    Ok(())
}

// --- Bad input --------------------------------------------------------------------------------------------

#[laravel::test]
async fn bad_json_types_are_field_errors(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;

    for bad in [
        json!(true),
        json!({ "id": list.id }),
        json!("1e3"),
        json!(0),
        json!(9_223_372_036_854_775_807_i64),
        json!(18_446_744_073_709_551_615_u64),
        json!(-9_223_372_036_854_775_807_i64),
    ] {
        let response = save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": bad.clone() })).await;
        let status = response.status().as_u16();
        assert_eq!(status, 422, "{bad} gave {status}: {}", response.text());
    }
    assert!(CompanyPartner::for_company(s.alpha.id, acme.id).await?.is_none());

    // An empty string reads as empty (as a form's empty field does): it clears.
    set_customer_pricelist(&s.alpha, &acme, Some(&list)).await?;
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": "" }))
        .await
        .assert_redirect();
    assert_eq!(pricelist_of(&s.alpha, &acme).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_hidden_here_customer_still_takes_a_pricelist(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;
    let mut row = set_customer_pricelist(&s.alpha, &acme, None).await?;
    audit::transaction(async || {
        update!(row { active: false }).await?;
        Ok(())
    })
    .await?;

    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    let row = CompanyPartner::for_company(s.alpha.id, acme.id).await?.expect("a row");
    assert_eq!(row.pricelist_id, Some(list.id));
    assert!(!row.active, "Hide here stays");
    assert_eq!(names_of(list.used_by_companies(s.beta.id).await?), ["Alpha"]);

    Ok(())
}

fn names_of(companies: Vec<Company>) -> Vec<String> {
    companies.into_iter().map(|company| company.name).collect()
}

#[laravel::test]
async fn without_pricelists_view_the_customer_editor_still_picks(app: Application) -> laravel::Result<()> {
    let s: TwoCompanies = two_companies().await?;
    let list = named(&s.alpha, "PHP", "Wholesale").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let ada = customer_editor(&s.alpha, "Ada Sales", "ada@cp-edges.test").await?;
    override_access(&s.alpha, &ada, &[(Permission::PricelistsView, false)]).await?;

    assert_eq!(
        options(&app, &ada, &s.alpha, &acme).await,
        [(list.id, "Wholesale".to_owned())]
    );
    save(&app, &ada, &s.alpha, &acme, json!({ "pricelist_id": list.id }))
        .await
        .assert_redirect();
    assert_eq!(chosen(&app, &ada, &s.alpha, &acme).await["name"], "Wholesale");
    let text = serde_json::to_string(&page_history(&app, &ada, page_url(&s.alpha, &acme)).await).expect("json");
    assert!(text.contains("Wholesale"), "{text}");

    Ok(())
}

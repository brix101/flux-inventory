//! Sprint 9 slice 1 (contacts core), tried at its edges: the database's guards on odd input,
//! deleting what contacts lean on, the duplicate check, who sees what, history that must not be
//! written or must not leak, and the routes before their handlers land.

use crate::support::{
    contact_manager_of, customer, customer_and_supplier, gamma, member_in, put_in_groups, set_terms, supplier,
    two_companies,
};
use app::audit;
use app::models::{AuditLog, Company, CompanyPartner, Partner, User, ViewableRoles};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn acting_in(company: &Company, user: &User) {
    laravel::context::add_hidden("company_id", company.id);
    audit::act_as(user);
}

async fn audit_rows(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows")
}

async fn contact_entries(partner: &Partner) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::subject_type.eq(Partner::RECORD_TYPE) & AuditLog::subject_id.eq(partner.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

async fn names(condition: db::Condition) -> laravel::Result<Vec<String>> {
    let mut names: Vec<String> = Partner::query()
        .filter(condition)
        .get()
        .await?
        .into_iter()
        .map(|partner| partner.name)
        .collect();
    names.sort();
    Ok(names)
}

// --- Database guards ------------------------------------------------------------------------

#[laravel::test]
async fn a_tax_id_refuses_newlines_other_scripts_and_more_than_32_characters(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    for tax_id in ["123\n456", "123\t456", "１２３４", "ñ123", &"1".repeat(33)] {
        let created = create!(Partner::factory() { owner_company: &s.alpha, tax_id: Some(tax_id) }).await;
        assert!(created.is_err(), "tax id {tax_id:?} was accepted");
    }
    create!(Partner::factory() { owner_company: &s.alpha, tax_id: Some("9".repeat(32)) }).await?;
    // A single letter or digit is enough.
    create!(Partner::factory() { owner_company: &s.alpha, tax_id: Some("/x/") }).await?;

    Ok(())
}

#[laravel::test]
async fn lowercase_letters_in_a_tax_id_clash_with_uppercase(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme =
        create!(Partner::factory() { name: "Acme Trading", owner_company: &s.alpha, tax_id: Some("ab-12/c") }).await?;

    let created = create!(Partner::factory() { owner_company: &s.beta, tax_id: Some("AB 12 C") }).await;
    assert!(created.is_err_and(|error| db::is_unique_violation(&error)));

    let duplicate = Partner::find_duplicate(Some("a.b.1.2.c"), None, None)
        .await?
        .expect("a clash");
    assert_eq!(duplicate.partner.id, acme.id);
    assert_eq!(duplicate.message(), "Already used by Acme Trading.");

    Ok(())
}

#[laravel::test]
async fn deleting_a_company_drops_its_settings_and_keeps_the_contact(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // A bare company: no groups or warehouse holding on to it.
    let delta = create!(Company::factory() { name: "Delta", code: "delta" }).await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    set_terms(&delta, &acme, Some(30), None).await?;
    set_terms(&s.beta, &acme, Some(15), None).await?;

    let id = delta.id;
    db::query!("DELETE FROM companies WHERE id = {id}").delete().await?;

    assert!(CompanyPartner::for_company(delta.id, acme.id).await?.is_none());
    assert!(CompanyPartner::for_company(s.beta.id, acme.id).await?.is_some());
    assert!(Partner::find(acme.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn a_contact_or_owner_that_is_still_used_cannot_be_deleted(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let delta = create!(Company::factory() { name: "Delta", code: "delta" }).await?;
    let acme = customer(&delta, "Acme Trading").await?;
    set_terms(&s.beta, &acme, Some(30), None).await?;

    let deleted = audit::transaction(async || acme.clone().delete().await).await;
    assert!(
        deleted.is_err_and(|error| is_restricted(&error, "company_partners_partner_id_foreign")),
        "a contact with a company's settings was deleted"
    );

    let id = delta.id;
    let deleted = db::transaction(async |_| db::query!("DELETE FROM companies WHERE id = {id}").delete().await).await;
    assert!(
        deleted.is_err_and(|error| is_restricted(&error, "partners_owner_company_id_foreign")),
        "the owner of a contact was deleted"
    );
    assert!(Partner::find(acme.id).await?.is_some());

    Ok(())
}

// --- The duplicate check --------------------------------------------------------------------

#[laravel::test]
async fn the_duplicate_check_skips_only_the_contact_itself(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = create!(Partner::factory() {
        name: "Acme Trading",
        owner_company: &s.alpha,
        tax_id: Some("111-222-333"),
    })
    .await?;
    let bay = create!(Partner::factory() {
        name: "Bayview Condo",
        owner_company: &s.beta,
        email: Some("info@bayview.ph"),
    })
    .await?;

    // Saving Acme with Bayview's email: its own tax id is fine, the email isn't.
    let clash = Partner::find_duplicate(Some("111222333"), Some("INFO@bayview.ph"), Some(acme.id))
        .await?
        .expect("Bayview's email");
    assert_eq!((clash.field, clash.partner.id), ("email", bay.id));

    // Saving Bayview with Acme's tax id.
    let clash = Partner::find_duplicate(Some("111 222 333"), Some("info@bayview.ph"), Some(bay.id))
        .await?
        .expect("Acme's tax id");
    assert_eq!((clash.field, clash.partner.id), ("tax_id", acme.id));

    Ok(())
}

#[laravel::test]
async fn the_duplicate_check_matches_whole_values_only(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Partner::factory() {
        owner_company: &s.alpha,
        tax_id: Some("123456"),
        email: Some("o'brien@acme.ph"),
    })
    .await?;

    // No prefix, wildcard or injection matching.
    for (tax_id, email) in [
        (Some("12345"), None),
        (Some("1234567"), None),
        (Some("1%"), None),
        (None, Some("%@acme.ph")),
        (None, Some("o_brien@acme.ph")),
        (None, Some("' or '1'='1")),
    ] {
        assert!(
            Partner::find_duplicate(tax_id, email, None).await?.is_none(),
            "{tax_id:?} {email:?} clashed"
        );
    }
    assert!(
        Partner::find_duplicate(None, Some("O'Brien@ACME.ph"), None)
            .await?
            .is_some()
    );

    Ok(())
}

// --- Who sees what ----------------------------------------------------------------------------

#[laravel::test]
async fn a_super_admin_sees_every_contact_and_a_member_without_groups_none(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Builders").await?;
    let apex = supplier(&s.beta, "Apex Steel").await?;

    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    assert_eq!(
        names(ViewableRoles::load(&admin, &s.alpha).await?.condition()).await?,
        ["Acme Builders", "Apex Steel"]
    );
    assert!(apex.ensure_can_view(&admin, &s.alpha).await.is_ok());

    // `two_companies` members belong to no group.
    assert!(
        names(ViewableRoles::load(&s.alpha_user, &s.alpha).await?.condition())
            .await?
            .is_empty()
    );
    let refused = acme
        .ensure_can_view(&s.alpha_user, &s.alpha)
        .await
        .expect_err("no view permission");
    assert_eq!(refused.status().as_u16(), 403);

    Ok(())
}

#[laravel::test]
async fn a_buyer_without_customer_view_sees_a_both_roles_contact_only_as_a_supplier(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    customer(&s.alpha, "Acme Builders").await?;
    let unified = customer_and_supplier(&s.alpha, "Unified Hardware").await?;
    supplier(&s.alpha, "Apex Steel").await?;

    let buyer = member_in(&s.alpha, "Pat Purchase", "pat@buyer.test", &["purchase_user"]).await?;
    assert_eq!(
        names(ViewableRoles::load(&buyer, &s.alpha).await?.condition()).await?,
        ["Apex Steel", "Unified Hardware"]
    );
    assert!(unified.can_view(&buyer, &s.alpha).await?);

    // An archived contact or one hidden here is still visible (it still opens); lists leave
    // them out with their own filters.
    let mut archived = unified.clone();
    audit::transaction(async || {
        update!(archived { active: false }).await?;
        Ok(())
    })
    .await?;
    assert!(archived.can_view(&buyer, &s.alpha).await?);

    Ok(())
}

#[laravel::test]
async fn a_hidden_contact_is_hidden_only_where_it_was_hidden(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    customer(&s.beta, "Bayview Condo").await?;

    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: gamma.id,
            partner_id: acme.id,
            active: false
        })
        .await?;
        // Shown again in Beta after being hidden.
        create!(CompanyPartner {
            company_id: s.beta.id,
            partner_id: acme.id,
            active: true,
            notes: Some("Call first")
        })
        .await
    })
    .await?;

    assert_eq!(names(Partner::hidden_in(gamma.id)).await?, ["Acme Trading"]);
    assert!(names(Partner::hidden_in(s.beta.id)).await?.is_empty());
    assert!(names(Partner::hidden_in(s.alpha.id)).await?.is_empty());
    // Combines with the role condition.
    assert_eq!(
        names(
            ViewableRoles {
                customers: true,
                suppliers: false
            }
            .condition()
                & !Partner::hidden_in(gamma.id)
        )
        .await?,
        ["Bayview Condo"]
    );

    Ok(())
}

// --- History ----------------------------------------------------------------------------------

#[laravel::test]
async fn an_edit_in_the_owning_company_is_one_row_there_and_none_elsewhere(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = contact_manager_of(&s.alpha, "Ana Reyes", "ana@contacts.test").await?;
    let ben = contact_manager_of(&s.beta, "Ben Cruz", "ben@contacts.test").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    acting_in(&s.alpha, &ana);
    audit::transaction(async || {
        let mut acme = acme.clone();
        update!(acme {
            phone: Some("+63 2 8812 3400")
        })
        .await?;
        Ok(())
    })
    .await?;

    let is_edit = |row: &&Value| row["recordType"] == "partner" && row["event"] == "updated";
    let in_alpha = audit_rows(&app, &ana, "/alpha/settings/audit").await;
    assert_eq!(in_alpha.iter().filter(is_edit).count(), 1, "listed once, not twice");
    let in_beta = audit_rows(&app, &ben, "/beta/settings/audit").await;
    assert_eq!(in_beta.iter().filter(is_edit).count(), 0);

    Ok(())
}

#[laravel::test]
async fn an_archive_from_beta_lists_in_the_owners_log_and_the_filters_find_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = contact_manager_of(&s.alpha, "Ana Reyes", "ana@contacts.test").await?;
    let ben = contact_manager_of(&s.beta, "Ben Cruz", "ben@contacts.test").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    acting_in(&s.beta, &ben);
    audit::transaction(async || {
        let mut acme = acme.clone();
        update!(acme { active: false }).await?;
        Ok(())
    })
    .await?;

    for (user, code) in [(&ana, "alpha"), (&ben, "beta")] {
        let rows = audit_rows(
            &app,
            user,
            &format!("/{code}/settings/audit?event=partner.archived&record_type=partner"),
        )
        .await;
        assert_eq!(rows.len(), 1, "{code}");
        assert_eq!(rows[0]["recordLabel"], "Acme Trading");
    }

    Ok(())
}

#[laravel::test]
async fn betas_settings_never_reach_alphas_audit_log_or_history(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = contact_manager_of(&s.alpha, "Ana Reyes", "ana@contacts.test").await?;
    let ben = contact_manager_of(&s.beta, "Ben Cruz", "ben@contacts.test").await?;
    // Owned by Alpha: its owner must still not see Beta's own settings.
    let acme = customer_and_supplier(&s.alpha, "Acme Trading").await?;

    acting_in(&s.beta, &ben);
    set_terms(&s.beta, &acme, Some(30), Some(60)).await?;
    acting_in(&s.alpha, &ana);
    set_terms(&s.alpha, &acme, Some(7), None).await?;

    let settings = |rows: &[Value]| {
        rows.iter()
            .filter(|row| row["recordType"] == "partner_settings")
            .cloned()
            .collect::<Vec<_>>()
    };
    let alpha_rows = settings(&audit_rows(&app, &ana, "/alpha/settings/audit").await);
    assert_eq!(alpha_rows.len(), 1);
    assert!(
        alpha_rows[0].to_string().contains("7 days"),
        "Alpha's own: {}",
        alpha_rows[0]
    );
    let beta_rows = settings(&audit_rows(&app, &ben, "/beta/settings/audit").await);
    assert_eq!(beta_rows.len(), 1);

    for (company, days) in [(&s.alpha, "7 days"), (&s.beta, "30 days")] {
        let history = audit::history(company.id, Partner::RECORD_TYPE, acme.id).await?;
        let history: Vec<Value> = history
            .iter()
            .map(|entry| serde_json::to_value(entry).expect("an entry"))
            .filter(|entry| entry["recordType"] == "partner_settings")
            .collect();
        assert_eq!(history.len(), 1, "{}", company.code);
        assert!(
            history[0].to_string().contains(days),
            "{}: {}",
            company.code,
            history[0]
        );
    }

    Ok(())
}

#[laravel::test]
async fn saves_that_change_nothing_write_no_history(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = create!(Partner::factory() {
        name: "Acme Trading",
        owner_company: &s.alpha,
        email: Some("sales@acme.ph"),
    })
    .await?;
    acting_in(&s.alpha, &s.alpha_user);
    set_terms(&s.alpha, &acme, Some(30), None).await?;
    let before = contact_entries(&acme).await?.len();

    audit::transaction(async || {
        let mut acme = Partner::find_or_fail(acme.id).await?;
        update!(acme {
            name: "Acme Trading",
            email: Some("sales@acme.ph"),
            is_customer: true
        })
        .await?;
        Ok(())
    })
    .await?;
    set_terms(&s.alpha, &acme, Some(30), None).await?;
    // A company row holding only the defaults (shown, due at once, no notes) says nothing.
    acting_in(&s.beta, &s.beta_user);
    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: s.beta.id,
            partner_id: acme.id
        })
        .await
    })
    .await?;

    assert_eq!(contact_entries(&acme).await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn a_failed_save_writes_no_history(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Partner::factory() { owner_company: &s.beta, email: Some("sales@acme.ph") }).await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    acting_in(&s.alpha, &s.alpha_user);
    let before = AuditLog::query().count().await?;

    let saved = audit::transaction(async || {
        let mut acme = acme.clone();
        update!(acme {
            name: "Acme Trading Corp"
        })
        .await?;
        update!(acme {
            email: Some("SALES@acme.ph")
        })
        .await?;
        Ok(())
    })
    .await;
    assert!(saved.is_err_and(|error| db::is_unique_violation(&error)));
    let terms = set_terms(&s.alpha, &acme, Some(400), None).await;
    assert!(terms.is_err_and(|error| db::is_check_violation(&error)));

    assert_eq!(AuditLog::query().count().await?, before);
    assert_eq!(Partner::find_or_fail(acme.id).await?.name, "Acme Trading");
    assert!(CompanyPartner::for_company(s.alpha.id, acme.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn clearing_terms_and_hiding_with_terms_read_plainly(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer_and_supplier(&s.alpha, "Acme Trading").await?;
    acting_in(&s.beta, &s.beta_user);

    set_terms(&s.beta, &acme, Some(30), None).await?;
    set_terms(&s.beta, &acme, None, None).await?;
    let latest = contact_entries(&acme).await?.pop().expect("an entry");
    assert_eq!(latest.event, "updated");
    assert_eq!(latest.changes.0.len(), 1);
    assert_eq!(latest.changes.0[0].field, "Customer payment terms");
    assert_eq!(latest.changes.0[0].old.as_deref(), Some("30 days"));
    // Empty terms mean due at once, and say so.
    assert_eq!(latest.changes.0[0].new.as_deref(), Some("Due at once"));

    // Hiding together with another change is an ordinary update listing both.
    let mut row = CompanyPartner::for_company(s.beta.id, acme.id).await?.expect("a row");
    audit::transaction(async || {
        update!(row {
            active: false,
            notes: Some("Stopped buying")
        })
        .await?;
        Ok(())
    })
    .await?;
    let latest = contact_entries(&acme).await?.pop().expect("an entry");
    assert_eq!(latest.event, "updated");
    let fields: Vec<&str> = latest.changes.0.iter().map(|change| change.field.as_str()).collect();
    assert_eq!(fields, ["Active", "Notes"]);

    Ok(())
}

// --- Routes before their handlers -------------------------------------------------------------

#[laravel::test]
async fn the_contact_routes_refuse_outsiders_and_guests(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.beta, "Acme Trading").await?;
    let id = acme.id;
    let gets = [
        "/beta/contacts".to_owned(),
        "/beta/contacts/create".to_owned(),
        "/beta/contacts/search?q=acme".to_owned(),
        format!("/beta/contacts/{id}"),
    ];

    // An Alpha-only member, even one holding every contact permission in Alpha.
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager", "purchase_manager"]).await?;
    for url in &gets {
        let status = app.get(url).acting_as(&s.alpha_user).await.status().as_u16();
        assert_eq!(status, 403, "GET {url}");
    }
    let status = app
        .get("/beta/contacts/export")
        .acting_as(&s.alpha_user)
        .await
        .status()
        .as_u16();
    assert_eq!(status, 403, "GET export");
    for (method, url) in [
        ("POST", "/beta/contacts".to_owned()),
        ("PUT", format!("/beta/contacts/{id}")),
        ("PUT", format!("/beta/contacts/{id}/settings")),
        ("POST", format!("/beta/contacts/{id}/archive")),
        ("DELETE", format!("/beta/contacts/{id}/archive")),
        ("POST", format!("/beta/contacts/{id}/company-archive")),
        ("DELETE", format!("/beta/contacts/{id}/company-archive")),
    ] {
        let body = json!({ "name": "Taken over", "customer_payment_days": 1 });
        let response = match method {
            "POST" => app.post(&url).acting_as(&s.alpha_user).json(body).await,
            "PUT" => app.put(&url).acting_as(&s.alpha_user).json(body).await,
            _ => app.delete(&url).acting_as(&s.alpha_user).await,
        };
        assert_eq!(response.status().as_u16(), 403, "{method} {url}");
    }

    for url in &gets {
        let status = app.get(url).await.status().as_u16();
        assert!(status == 302 || status == 401, "a guest got {status} for GET {url}");
    }
    let status = app
        .put(format!("/beta/contacts/{id}/settings"))
        .json(json!({ "customer_payment_days": 1 }))
        .await
        .status()
        .as_u16();
    assert!(status == 302 || status == 401, "a guest got {status} for PUT settings");

    let acme = Partner::find_or_fail(id).await?;
    assert_eq!(acme.name, "Acme Trading");
    assert_eq!(CompanyPartner::query().count().await?, 0);

    Ok(())
}

/// `restrict_on_delete` raises Postgres' `restrict_violation` (23001), which
/// `db::is_foreign_key_violation` (23503) doesn't recognise: match the constraint's message.
fn is_restricted(error: &laravel::Error, constraint: &str) -> bool {
    let message = error.to_string();
    message.contains("violates RESTRICT setting of foreign key constraint") && message.contains(constraint)
}

/// Holds before and after the handlers land: an unknown contact is a 404 on every `{partner}`
/// route, and nothing is written.
#[laravel::test]
async fn a_contact_that_does_not_exist_is_404_on_every_route(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager", "purchase_manager"]).await?;
    let before = AuditLog::query().count().await?;
    let id = 999_999_999;

    let status = app
        .get(format!("/alpha/contacts/{id}"))
        .acting_as(&s.alpha_user)
        .await
        .status()
        .as_u16();
    assert_eq!(status, 404, "GET");
    for (method, url) in [
        ("PUT", format!("/alpha/contacts/{id}")),
        ("PUT", format!("/alpha/contacts/{id}/settings")),
        ("POST", format!("/alpha/contacts/{id}/archive")),
        ("DELETE", format!("/alpha/contacts/{id}/archive")),
        ("POST", format!("/alpha/contacts/{id}/company-archive")),
        ("DELETE", format!("/alpha/contacts/{id}/company-archive")),
    ] {
        let body = json!({ "name": "Changed", "is_customer": true, "customer_payment_days": 1 });
        let response = match method {
            "POST" => app.post(&url).acting_as(&s.alpha_user).json(body).await,
            "PUT" => app.put(&url).acting_as(&s.alpha_user).json(body).await,
            _ => app.delete(&url).acting_as(&s.alpha_user).await,
        };
        assert_eq!(response.status().as_u16(), 404, "{method} {url}");
    }

    assert_eq!(CompanyPartner::query().count().await?, 0);
    assert_eq!(AuditLog::query().count().await?, before);

    Ok(())
}

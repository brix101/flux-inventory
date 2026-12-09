//! Shared contacts below the screens: the database's guards, who may see a contact, and the
//! history of the shared details and of each company's settings.

use crate::support::{
    contact_manager_of, customer, customer_and_supplier, gamma, join, put_in_groups, set_terms, supplier, two_companies,
};
use app::access::{self, DEFAULT_GROUPS, Permission};
use app::audit;
use app::models::{AuditLog, Company, CompanyPartner, GroupPermission, Partner, User, ViewableRoles};
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::Value;

/// Writes that follow are made by `user` from `company`, as a request there would make them.
fn acting_in(company: &Company, user: &User) {
    laravel::context::add_hidden("company_id", company.id);
    audit::act_as(user);
}

/// The Audit log page's rows as `user` sees them in the company with this code.
async fn audit_rows(app: &Application, user: &User, code: &str) -> Vec<Value> {
    let page = app
        .get(format!("/{code}/settings/audit"))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows")
}

/// The contact's History as the company sees it, as the page sends it.
async fn history(company: &Company, partner: &Partner) -> laravel::Result<Vec<Value>> {
    let entries = audit::history(company.id, Partner::RECORD_TYPE, partner.id).await?;
    Ok(entries
        .iter()
        .map(|entry| serde_json::to_value(entry).expect("an entry"))
        .collect())
}

async fn partner_entries(partner: &Partner) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::subject_type.eq(Partner::RECORD_TYPE) & AuditLog::subject_id.eq(partner.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

async fn ids(condition: db::Condition) -> laravel::Result<Vec<String>> {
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

#[test]
fn the_contact_types_are_filters_and_shared() {
    for record_type in ["partner", "partner_settings"] {
        assert!(audit::RECORD_TYPES.contains(&record_type));
    }
    for event in [
        "partner.archived",
        "partner.restored",
        "partner.hidden",
        "partner.shown",
    ] {
        assert!(audit::EVENTS.contains(&event));
    }
    assert!(audit::SHARED_RECORD_TYPES.contains(&"partner"));
    assert!(!audit::SHARED_RECORD_TYPES.contains(&"partner_settings"));
}

#[laravel::test]
async fn a_contact_is_a_customer_a_supplier_or_both(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    let neither = create!(Partner::factory() {
        owner_company: &s.alpha,
        is_customer: false,
        is_supplier: false,
    })
    .await;
    assert!(neither.is_err_and(|error| db::is_check_violation(&error)));

    let both = customer_and_supplier(&s.alpha, "Unified Hardware").await?;
    assert_eq!(both.roles().len(), 2);
    assert_eq!(supplier(&s.alpha, "Apex Steel").await?.roles().len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_tax_id_is_letters_digits_and_a_little_punctuation(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    for tax_id in ["---", " ", "12#34", "123_456"] {
        let created = create!(Partner::factory() { owner_company: &s.alpha, tax_id: Some(tax_id) }).await;
        assert!(
            created.is_err_and(|error| db::is_check_violation(&error)),
            "tax id {tax_id:?} was accepted"
        );
    }
    create!(Partner::factory() { owner_company: &s.alpha, tax_id: Some("123-456.789/000 A") }).await?;

    Ok(())
}

#[laravel::test]
async fn tax_ids_clash_ignoring_case_spaces_and_punctuation(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Partner::factory() { owner_company: &s.alpha, tax_id: Some("123-456-789-000a") }).await?;

    for tax_id in ["123456789000A", "123 456 789 000 a", "123.456/789-000A"] {
        let created = create!(Partner::factory() { owner_company: &s.beta, tax_id: Some(tax_id) }).await;
        assert!(
            created.is_err_and(|error| db::is_unique_violation(&error)),
            "tax id {tax_id:?} was accepted"
        );
    }
    create!(Partner::factory() { owner_company: &s.beta, tax_id: Some("123-456-789-001A") }).await?;

    Ok(())
}

#[laravel::test]
async fn emails_clash_ignoring_case(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    create!(Partner::factory() { owner_company: &s.alpha, email: Some("sales@acme.ph") }).await?;

    let created = create!(Partner::factory() { owner_company: &s.beta, email: Some("Sales@ACME.ph") }).await;
    assert!(created.is_err_and(|error| db::is_unique_violation(&error)));

    Ok(())
}

#[laravel::test]
async fn empty_tax_ids_and_emails_never_clash_and_names_may_repeat(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    for _ in 0..2 {
        create!(Partner::factory() {
            name: "Acme Trading",
            owner_company: &s.alpha,
            tax_id: None::<String>,
            email: None::<String>,
        })
        .await?;
    }
    assert_eq!(
        Partner::query()
            .filter(Partner::name.eq("Acme Trading"))
            .count()
            .await?,
        2
    );

    Ok(())
}

#[laravel::test]
async fn an_archived_contact_still_holds_its_tax_id_and_email(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = create!(Partner::factory() {
        name: "Acme Trading",
        owner_company: &s.alpha,
        tax_id: Some("123-456-789-000"),
        email: Some("sales@acme.ph"),
        active: false,
    })
    .await?;

    let by_tax_id = create!(Partner::factory() { owner_company: &s.beta, tax_id: Some("123456789000") }).await;
    assert!(by_tax_id.is_err_and(|error| db::is_unique_violation(&error)));
    let by_email = create!(Partner::factory() { owner_company: &s.beta, email: Some("SALES@acme.ph") }).await;
    assert!(by_email.is_err_and(|error| db::is_unique_violation(&error)));

    // The check the forms run finds the same clashes first, and names the contact.
    let duplicate = Partner::find_duplicate(Some("123 456 789 000"), None, None)
        .await?
        .expect("a tax id clash");
    assert_eq!(duplicate.field, "tax_id");
    assert_eq!(duplicate.partner.id, acme.id);
    assert_eq!(duplicate.message(), "Already used by Acme Trading (archived).");

    let duplicate = Partner::find_duplicate(None, Some(" Sales@Acme.PH "), None)
        .await?
        .expect("an email clash");
    assert_eq!(duplicate.field, "email");

    // The tax id is checked first; the contact itself never clashes with its own values.
    let both = Partner::find_duplicate(Some("123456789000"), Some("sales@acme.ph"), None).await?;
    assert_eq!(both.map(|duplicate| duplicate.field), Some("tax_id"));
    assert!(
        Partner::find_duplicate(Some("123456789000"), Some("sales@acme.ph"), Some(acme.id))
            .await?
            .is_none()
    );
    assert!(
        Partner::find_duplicate(Some("999"), Some("other@acme.ph"), None)
            .await?
            .is_none()
    );
    assert!(Partner::find_duplicate(Some("--"), Some("  "), None).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_rename_from_alpha_of_betas_contact_is_one_entry_in_both_logs(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let ana = contact_manager_of(&s.alpha, "Ana Reyes", "ana@contacts.test").await?;
    let ben = contact_manager_of(&s.beta, "Ben Cruz", "ben@contacts.test").await?;
    let gil = contact_manager_of(&gamma, "Gil Gomez", "gil@contacts.test").await?;
    let acme = customer(&s.beta, "Acme Trading").await?;

    acting_in(&s.alpha, &ana);
    audit::transaction(async || {
        let mut acme = acme.clone();
        update!(acme {
            name: "Acme Trading Corp"
        })
        .await?;
        Ok(())
    })
    .await?;

    let renames: Vec<AuditLog> = partner_entries(&acme)
        .await?
        .into_iter()
        .filter(|log| log.event == "updated")
        .collect();
    assert_eq!(renames.len(), 1, "one entry");
    assert_eq!(renames[0].record_type, "partner");
    assert_eq!(renames[0].company_id, Some(s.alpha.id), "logged where it was made");
    assert_eq!(renames[0].owner_company_id, Some(s.beta.id), "and listed for the owner");
    assert_eq!(renames[0].user_name, "Ana Reyes");
    assert_eq!(renames[0].changes.0[0].field, "Name");
    assert_eq!(renames[0].changes.0[0].new.as_deref(), Some("Acme Trading Corp"));

    let is_rename = |row: &&Value| row["recordType"] == "partner" && row["recordLabel"] == "Acme Trading Corp";
    let in_alpha: Vec<Value> = audit_rows(&app, &ana, "alpha")
        .await
        .into_iter()
        .filter(|row| is_rename(&row))
        .collect();
    let in_beta: Vec<Value> = audit_rows(&app, &ben, "beta")
        .await
        .into_iter()
        .filter(|row| is_rename(&row))
        .collect();
    assert_eq!(in_alpha.len(), 1);
    assert_eq!(in_beta.len(), 1);
    assert_eq!(in_alpha[0]["id"], in_beta[0]["id"], "the same entry");
    assert_eq!(in_beta[0]["madeIn"], "Alpha");
    assert!(
        audit_rows(&app, &gil, "gamma")
            .await
            .iter()
            .all(|row| row["recordType"] != "partner"),
        "not in a third company's log"
    );

    // The contact's history shows it from any company, the third one included.
    for company in [&s.alpha, &s.beta, &gamma] {
        assert!(
            history(company, &acme)
                .await?
                .iter()
                .any(|entry| entry["recordLabel"] == "Acme Trading Corp"),
            "missing from {}'s history",
            company.code
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_companys_settings_are_logged_in_that_company_only(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = customer_and_supplier(&s.alpha, "Apex Steel").await?;

    acting_in(&s.beta, &s.beta_user);
    let row = set_terms(&s.beta, &apex, None, Some(45)).await?;

    let logs = partner_entries(&apex).await?;
    let settings: Vec<&AuditLog> = logs
        .iter()
        .filter(|log| log.record_type == "partner_settings")
        .collect();
    assert_eq!(settings.len(), 1);
    assert_eq!(settings[0].record_id, row.id);
    assert_eq!(settings[0].event, "updated", "the first save reads as a change");
    assert_eq!(settings[0].company_id, Some(s.beta.id));
    assert_eq!(settings[0].owner_company_id, None, "never in the owner's log");
    assert_eq!(settings[0].record_label, "Apex Steel");
    // Only what was set: not Active = Yes, not the empty customer terms.
    let changes = &settings[0].changes.0;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].field, "Supplier payment terms");
    assert_eq!(changes[0].old, None);
    assert_eq!(changes[0].new.as_deref(), Some("45 days"));

    set_terms(&s.beta, &apex, Some(1), Some(45)).await?;
    let latest = partner_entries(&apex).await?.pop().expect("an entry");
    assert_eq!(latest.changes.0[0].field, "Customer payment terms");
    assert_eq!(latest.changes.0[0].new.as_deref(), Some("1 day"));

    let settings_in = async |company: &Company| {
        let entries = history(company, &apex).await?;
        Ok::<_, laravel::Error>(
            entries
                .iter()
                .filter(|entry| entry["recordType"] == "partner_settings")
                .count(),
        )
    };
    assert_eq!(settings_in(&s.beta).await?, 2);
    assert_eq!(settings_in(&s.alpha).await?, 0, "never in another company's history");

    Ok(())
}

#[laravel::test]
async fn hiding_a_contact_here_writes_hidden_then_shown(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    acting_in(&s.beta, &s.beta_user);
    let row = audit::transaction(async || {
        create!(CompanyPartner {
            company_id: s.beta.id,
            partner_id: acme.id,
            active: false,
        })
        .await
    })
    .await?;
    audit::transaction(async || {
        let mut row = row.clone();
        update!(row { active: true }).await?;
        Ok(())
    })
    .await?;

    let events: Vec<(String, Option<i64>)> = partner_entries(&acme)
        .await?
        .into_iter()
        .filter(|log| log.record_type == "partner_settings")
        .map(|log| (log.event, log.company_id))
        .collect();
    assert_eq!(
        events,
        [
            ("partner.hidden".to_owned(), Some(s.beta.id)),
            ("partner.shown".to_owned(), Some(s.beta.id))
        ]
    );

    Ok(())
}

#[laravel::test]
async fn archiving_a_contact_writes_archived_then_restored(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    acting_in(&s.alpha, &s.alpha_user);
    for active in [false, true] {
        audit::transaction(async || {
            let mut acme = Partner::find_or_fail(acme.id).await?;
            update!(acme { active: active }).await?;
            Ok(())
        })
        .await?;
    }

    let events: Vec<String> = partner_entries(&acme).await?.into_iter().map(|log| log.event).collect();
    assert_eq!(events, ["created", "partner.archived", "partner.restored"]);

    Ok(())
}

#[laravel::test]
async fn the_owner_shows_by_name_in_the_history(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    acting_in(&s.alpha, &s.alpha_user);
    audit::transaction(async || {
        let mut acme = acme.clone();
        update!(acme {
            owner_company_id: s.beta.id
        })
        .await?;
        Ok(())
    })
    .await?;

    let latest = partner_entries(&acme).await?.pop().expect("an entry");
    assert_eq!(latest.changes.0[0].field, "Owner");
    assert_eq!(latest.changes.0[0].old.as_deref(), Some("Alpha"));
    assert_eq!(latest.changes.0[0].new.as_deref(), Some("Beta"));

    Ok(())
}

#[laravel::test]
async fn only_the_purchase_and_sales_managers_edit_shared_contacts(_app: Application) -> laravel::Result<()> {
    let holders: Vec<&str> = DEFAULT_GROUPS
        .iter()
        .filter(|group| group.permissions.contains(&Permission::PartnersEdit))
        .map(|group| group.key)
        .collect();
    assert_eq!(holders, ["purchase_manager", "sales_manager"]);
    assert_eq!(Permission::PartnersEdit.name(), "partners:edit");
    assert_eq!(Permission::PartnersEdit.app(), access::App::General);

    // As stored for a new company.
    let s = two_companies().await?;
    let mut stored: Vec<String> = Vec::new();
    for group in app::models::Group::query()
        .filter(app::models::Group::company_id.eq(s.alpha.id))
        .get()
        .await?
    {
        let grants = GroupPermission::query()
            .filter(GroupPermission::group_id.eq(group.id) & GroupPermission::permission.eq("partners:edit"))
            .exists()
            .await?;
        if grants {
            stored.push(group.key.clone().unwrap_or_default());
        }
    }
    stored.sort();
    assert_eq!(stored, ["purchase_manager", "sales_manager"]);

    Ok(())
}

#[laravel::test]
async fn a_member_sees_the_roles_their_permissions_cover(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    customer(&s.alpha, "Acme Builders").await?;
    supplier(&s.alpha, "Apex Steel").await?;
    customer_and_supplier(&s.beta, "Unified Hardware").await?;

    assert_eq!(
        ids(ViewableRoles {
            customers: true,
            suppliers: false
        }
        .condition())
        .await?,
        ["Acme Builders", "Unified Hardware"]
    );
    assert_eq!(
        ids(ViewableRoles {
            customers: false,
            suppliers: true
        }
        .condition())
        .await?,
        ["Apex Steel", "Unified Hardware"]
    );
    assert_eq!(
        ids(ViewableRoles {
            customers: true,
            suppliers: true
        }
        .condition())
        .await?,
        ["Acme Builders", "Apex Steel", "Unified Hardware"]
    );
    assert!(
        ids(ViewableRoles {
            customers: false,
            suppliers: false
        }
        .condition())
        .await?
        .is_empty()
    );

    // Sales: own documents has customers:view and no suppliers:view.
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_own"]).await?;
    assert_eq!(
        ids(ViewableRoles::load(&s.alpha_user, &s.alpha).await?.condition()).await?,
        ["Acme Builders", "Unified Hardware"]
    );

    Ok(())
}

#[laravel::test]
async fn a_contact_outside_the_users_roles_is_refused(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let apex = supplier(&s.alpha, "Apex Steel").await?;
    let unified = customer_and_supplier(&s.alpha, "Unified Hardware").await?;
    let acme = customer(&s.alpha, "Acme Builders").await?;

    let sales = create!(User::factory() { name: "Sam Sales" }).await?;
    join(&s.alpha, &sales).await?;
    put_in_groups(&s.alpha, &sales, &["sales_own"]).await?;
    let buyer = create!(User::factory() { name: "Pat Purchase" }).await?;
    join(&s.alpha, &buyer).await?;
    put_in_groups(&s.alpha, &buyer, &["purchase_user"]).await?;

    assert!(apex.ensure_can_view(&sales, &s.alpha).await.is_err());
    assert!(unified.ensure_can_view(&sales, &s.alpha).await.is_ok());
    assert!(acme.ensure_can_view(&sales, &s.alpha).await.is_ok());

    assert!(apex.ensure_can_view(&buyer, &s.alpha).await.is_ok());
    assert!(unified.ensure_can_view(&buyer, &s.alpha).await.is_ok());
    assert!(acme.ensure_can_view(&buyer, &s.alpha).await.is_err());

    // Nothing in Beta, where neither is a member.
    assert!(unified.ensure_can_view(&sales, &s.beta).await.is_err());

    Ok(())
}

#[laravel::test]
async fn hiding_in_one_company_leaves_the_others_alone(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    customer(&s.alpha, "Bayview Condo").await?;
    let casa = customer(&s.beta, "Casa Verde").await?;

    audit::transaction(async || {
        create!(CompanyPartner {
            company_id: s.beta.id,
            partner_id: acme.id,
            active: false
        })
        .await?;
        // Terms alone don't hide.
        create!(CompanyPartner {
            company_id: s.beta.id,
            partner_id: casa.id,
            customer_payment_days: Some(30)
        })
        .await?;
        Ok(())
    })
    .await?;

    assert_eq!(ids(Partner::hidden_in(s.beta.id)).await?, ["Acme Trading"]);
    assert_eq!(
        ids(!Partner::hidden_in(s.beta.id)).await?,
        ["Bayview Condo", "Casa Verde"]
    );
    assert!(ids(Partner::hidden_in(s.alpha.id)).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_payment_days_stay_within_a_year(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    for days in [-1, 366] {
        let created = create!(CompanyPartner {
            company_id: s.alpha.id,
            partner_id: acme.id,
            customer_payment_days: Some(days),
        })
        .await;
        assert!(
            created.is_err_and(|error| db::is_check_violation(&error)),
            "{days} days"
        );
    }
    create!(CompanyPartner {
        company_id: s.alpha.id,
        partner_id: acme.id,
        supplier_payment_days: Some(365)
    })
    .await?;

    let twice = create!(CompanyPartner {
        company_id: s.alpha.id,
        partner_id: acme.id
    })
    .await;
    assert!(
        twice.is_err_and(|error| db::is_unique_violation(&error)),
        "one row per company"
    );

    Ok(())
}

/// The static contact routes sit in the scoped group, the `{partner}` ones in another: the
/// static ones must still win. The export route is throttled, so its rate limit headers show it
/// was reached; `/contacts/{partner}` has none.
#[laravel::test]
async fn the_static_contact_routes_win_over_a_contact_id(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    let export = app.get("/alpha/contacts/export").acting_as(&s.alpha_user).await;
    export.assert_header("x-ratelimit-limit", "10");

    let contact = app
        .get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(&s.alpha_user)
        .await;
    assert!(contact.headers().get("x-ratelimit-limit").is_none());

    Ok(())
}

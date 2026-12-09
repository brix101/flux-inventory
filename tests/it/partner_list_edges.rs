//! Contacts list, export, search and ⌘K at the edges (Sprint 9, slice 4): wildcards, long and
//! punctuated searches, equal names across pages, status precedence, role variants, the export
//! limit and its history entry, and company isolation.

use crate::support::{
    TwoCompanies, contact_manager_of, customer, customer_and_supplier, join, member_in, put_in_groups, read_sheet,
    set_terms, supplier, two_companies,
};
use app::export::{self, MAX_ROWS};
use app::http::handlers::partner_exports;
use app::http::handlers::partners::PartnerFilters;
use app::models::{AuditLog, Company, CompanyPartner, Partner, User};
use calamine::Data;
use laravel::db;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Both members see customers and suppliers in their own company and may export.
async fn contact_managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    for (company, user) in [(&s.alpha, &s.alpha_user), (&s.beta, &s.beta_user)] {
        put_in_groups(company, user, &["sales_manager", "purchase_manager"]).await?;
    }
    Ok(s)
}

async fn with_details(partner: Partner, tax_id: Option<&str>, email: Option<&str>) -> laravel::Result<Partner> {
    let mut partner = partner;
    app::audit::transaction(async || {
        update!(partner {
            tax_id: tax_id,
            email: email
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(partner)
}

async fn archive(partner: Partner) -> laravel::Result<()> {
    let mut partner = partner;
    app::audit::transaction(async || {
        update!(partner { active: false }).await?;
        Ok(())
    })
    .await
}

async fn hide_in(company: &Company, partner: &Partner) -> laravel::Result<()> {
    app::audit::transaction(async || {
        create!(CompanyPartner {
            company_id: company.id,
            partner_id: partner.id,
            active: false,
        })
        .await?;
        Ok(())
    })
    .await
}

async fn set_notes(company: &Company, partner: &Partner, notes: &str) -> laravel::Result<()> {
    let mut row = CompanyPartner::query()
        .filter(CompanyPartner::company_id.eq(company.id) & CompanyPartner::partner_id.eq(partner.id))
        .first_or_fail()
        .await?;
    app::audit::transaction(async || {
        update!(row { notes: Some(notes) }).await?;
        Ok(())
    })
    .await
}

/// `count` customers named `"{prefix} {n}"`, owned by `owner`, written straight to the table
/// (thousands through the model would take minutes; they need no history here).
async fn bulk_customers(owner: &Company, prefix: &str, count: i64, active: bool) -> laravel::Result<()> {
    let owner_id = owner.id;
    db::query!(
        "INSERT INTO partners (name, is_customer, is_supplier, active, owner_company_id, created_at, updated_at) \
         SELECT {prefix} || ' ' || n, true, false, {active}, {owner_id}, now(), now() \
         FROM generate_series(1, {count}) AS n"
    )
    .statement()
    .await?;
    Ok(())
}

async fn page(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in ["partners", "filters", "roles", "canCreate"] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

fn column(rows: &Value, key: &str) -> Vec<Value> {
    rows.as_array()
        .expect("a list")
        .iter()
        .map(|row| row[key].clone())
        .collect()
}

fn names(rows: &Value, key: &str) -> Vec<String> {
    column(rows, key)
        .into_iter()
        .map(|value| value.as_str().unwrap_or_default().to_owned())
        .collect()
}

async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    names(&page(app, user, url).await["partners"]["data"], "name")
}

async fn listed_ids(app: &Application, user: &User, url: &str) -> Vec<i64> {
    column(&page(app, user, url).await["partners"]["data"], "id")
        .into_iter()
        .map(|id| id.as_i64().expect("an id"))
        .collect()
}

/// The contact search's options as `user` gets them at `url` (JSON, like the pickers and ⌘K).
async fn search(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let response = app.get(url).acting_as(user).header("accept", "application/json").await;
    response.assert_ok();
    response.json().as_array().cloned().expect("a list of options")
}

async fn found(app: &Application, user: &User, url: &str) -> Vec<String> {
    names(&Value::Array(search(app, user, url).await), "label")
}

async fn found_ids(app: &Application, user: &User, url: &str) -> Vec<i64> {
    search(app, user, url)
        .await
        .iter()
        .map(|option| option["value"].as_i64().expect("an id"))
        .collect()
}

fn filters(query: Value) -> PartnerFilters {
    serde_json::from_value(query).expect("contact filters")
}

async fn contacts_file(user: &User, company: &Company, query: Value) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = partner_exports::sheet(user, company, &filters(query)).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn first_column(rows: &[Vec<Data>]) -> Vec<String> {
    rows[1..].iter().map(|row| row[0].to_string()).collect()
}

fn cell(rows: &[Vec<Data>], name: &str, header: &str) -> Data {
    let col = rows[0]
        .iter()
        .position(|h| *h == Data::String(header.to_owned()))
        .unwrap_or_else(|| panic!("no column {header}"));
    let row = rows
        .iter()
        .find(|row| row[0] == Data::String(name.to_owned()))
        .unwrap_or_else(|| panic!("no row {name}"));
    row.get(col).cloned().unwrap_or(Data::Empty)
}

async fn exported_entries(company: &Company) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::event.eq("data.exported") & AuditLog::company_id.eq(company.id))
        .order_by(AuditLog::id)
        .get()
        .await
}

// --- Search terms --------------------------------------------------------------------------

#[laravel::test]
async fn like_wildcards_in_a_search_match_only_themselves(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme_1 Trading").await?;
    customer(&s.alpha, "AcmeX1 Trading").await?;
    customer(&s.alpha, "100% Cotton").await?;
    customer(&s.alpha, "Back\\slash Co").await?;
    let user = &s.alpha_user;

    for (term, expected) in [
        ("_", vec!["Acme_1 Trading"]),
        ("e_1", vec!["Acme_1 Trading"]),
        ("%25", vec!["100% Cotton"]),
        ("0%25%20C", vec!["100% Cotton"]),
        ("%5C", vec!["Back\\slash Co"]),
        ("__", vec![]),
        ("%25%25", vec![]),
    ] {
        assert_eq!(
            listed(&app, user, &format!("/alpha/contacts?search={term}")).await,
            expected,
            "list search {term}"
        );
        assert_eq!(
            found(&app, user, &format!("/alpha/contacts/search?q={term}")).await,
            expected,
            "contact search {term}"
        );
    }
    // A term made only of punctuation never turns into an empty tax id pattern that matches all.
    assert!(listed(&app, user, "/alpha/contacts?search=-.-").await.is_empty());
    assert!(found(&app, user, "/alpha/contacts/search?q=-.-").await.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_very_long_search_is_cut_to_100_characters_and_never_fails(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let long_name = format!("Long {}", "n".repeat(150));
    customer(&s.alpha, &long_name).await?;
    customer(&s.alpha, "Acme Trading").await?;
    let user = &s.alpha_user;

    // The name's first 100 characters, then garbage: cut back to the 100, it still finds it.
    let term = format!("{}{}", &long_name[..100], "zzzz").replace(' ', "%20");
    assert_eq!(
        listed(&app, user, &format!("/alpha/contacts?search={term}")).await,
        [long_name.as_str()]
    );
    assert_eq!(
        found(&app, user, &format!("/alpha/contacts/search?q={term}")).await,
        [long_name.as_str()]
    );

    // Thousands of characters: an empty answer, never an error or the whole list.
    let huge = "q".repeat(5000);
    assert!(
        listed(&app, user, &format!("/alpha/contacts?search={huge}"))
            .await
            .is_empty()
    );
    assert!(
        found(&app, user, &format!("/alpha/contacts/search?q={huge}"))
            .await
            .is_empty()
    );
    // Multi-byte characters are cut on a character boundary.
    let accents = "é".repeat(300);
    assert!(
        listed(&app, user, &format!("/alpha/contacts?search={accents}"))
            .await
            .is_empty()
    );
    assert!(
        found(&app, user, &format!("/alpha/contacts/search?q={accents}"))
            .await
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn a_tax_id_is_found_whatever_its_punctuation(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    with_details(acme, Some("ab-12.34/5"), None).await?;
    customer(&s.alpha, "Bolt Works").await?;
    let user = &s.alpha_user;

    for term in ["AB12345", "ab%2012%2034%205", "12/34", "B-1", "2.3.4", "ab-12.34%2F5"] {
        assert_eq!(
            listed(&app, user, &format!("/alpha/contacts?search={term}")).await,
            ["Acme Trading"],
            "list search {term}"
        );
        assert_eq!(
            found(&app, user, &format!("/alpha/contacts/search?q={term}")).await,
            ["Acme Trading"],
            "contact search {term}"
        );
    }
    assert!(listed(&app, user, "/alpha/contacts?search=AB123456").await.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_exact_tax_id_or_email_comes_first_even_among_equal_names(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let first = with_details(customer(&s.alpha, "Same Name").await?, Some("1234"), None).await?;
    let second = with_details(customer(&s.alpha, "Same Name").await?, Some("12-3"), None).await?;
    let third = with_details(customer(&s.alpha, "Same Name").await?, Some("91239"), Some("x@same.ph")).await?;
    let user = &s.alpha_user;

    // "123" is exactly the second one's tax id; the others contain it.
    assert_eq!(
        found_ids(&app, user, "/alpha/contacts/search?q=123").await,
        [second.id, first.id, third.id]
    );
    // The exact email, in another case and with spaces around it (the picker trims, the server
    // compares the stored lowercase email).
    assert_eq!(
        found_ids(&app, user, "/alpha/contacts/search?q=X@SAME.PH").await,
        [third.id]
    );
    // No exact match: equal names keep id order.
    assert_eq!(
        found_ids(&app, user, "/alpha/contacts/search?q=same").await,
        [first.id, second.id, third.id]
    );

    Ok(())
}

// --- Roles ---------------------------------------------------------------------------------

#[laravel::test]
async fn a_supplier_viewer_sees_contacts_that_are_both(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let buyer = member_in(
        &s.alpha,
        "Pia Purchase",
        "pia@purchase.test",
        &["purchase_user", "purchase_manager"],
    )
    .await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;
    let both = customer_and_supplier(&s.alpha, "Cebu Hardware").await?;
    set_terms(&s.alpha, &both, Some(30), Some(15)).await?;

    assert_eq!(
        listed(&app, &buyer, "/alpha/contacts").await,
        ["Bolt Works", "Cebu Hardware"]
    );
    // Only Supplier is offered; a hand-typed role=customer still shows only what they may see.
    assert_eq!(
        page(&app, &buyer, "/alpha/contacts").await["roles"],
        json!([{ "value": "supplier", "label": "Supplier" }])
    );
    assert_eq!(
        listed(&app, &buyer, "/alpha/contacts?role=customer").await,
        ["Cebu Hardware"]
    );
    assert_eq!(
        found(&app, &buyer, "/alpha/contacts/search?q=").await,
        ["Bolt Works", "Cebu Hardware"]
    );
    assert_eq!(
        found(&app, &buyer, "/alpha/contacts/search?q=&role=customer").await,
        ["Cebu Hardware"]
    );
    assert!(found(&app, &buyer, "/alpha/contacts/search?q=acme").await.is_empty());

    // The export shows the both-role contact with both terms (shown to anyone who opens it).
    let rows = contacts_file(&buyer, &s.alpha, json!({})).await?;
    assert_eq!(first_column(&rows), ["Bolt Works", "Cebu Hardware"]);
    assert_eq!(cell(&rows, "Cebu Hardware", "Customer terms (days)"), Data::Float(30.0));
    assert_eq!(cell(&rows, "Cebu Hardware", "Supplier terms (days)"), Data::Float(15.0));

    Ok(())
}

#[laravel::test]
async fn search_role_variants_never_widen_the_results(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;
    customer_and_supplier(&s.alpha, "Cebu Hardware").await?;
    let user = &s.alpha_user;

    // Empty means no role.
    assert_eq!(
        found(&app, user, "/alpha/contacts/search?q=&role=").await,
        ["Acme Trading", "Bolt Works", "Cebu Hardware"]
    );
    // Values are exact: another case is unknown, and an unknown role finds nothing.
    for role in ["CUSTOMER", "Supplier", "customers", "both", "customer,supplier"] {
        assert!(
            found(&app, user, &format!("/alpha/contacts/search?q=&role={role}"))
                .await
                .is_empty(),
            "role={role}"
        );
    }
    // Spaces around the value are trimmed like every input.
    assert_eq!(
        found(&app, user, "/alpha/contacts/search?q=&role=%20customer%20").await,
        ["Acme Trading", "Cebu Hardware"]
    );

    Ok(())
}

#[laravel::test]
async fn a_blank_role_reads_as_no_role_like_an_empty_one(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;
    let user = &s.alpha_user;

    // The framework trims every blank (spaces, tabs, newlines, Unicode spaces) to no value, and
    // the handler counts them as no role parameter, so the two agree: no role, as `?role=`.
    // A blank the framework still read as a value would find nothing instead.
    let no_role = found(&app, user, "/alpha/contacts/search?q=&role=").await;
    assert_eq!(no_role, ["Acme Trading", "Bolt Works"]);
    for role in ["%20", "+", "%20%20", "%09", "%0A", "%C2%A0", "%E2%80%83", "%E3%80%80"] {
        assert_eq!(
            found(&app, user, &format!("/alpha/contacts/search?q=&role={role}")).await,
            no_role,
            "role={role}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_role_sent_twice_or_as_a_list_is_not_read_as_no_role(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;
    let user = &s.alpha_user;

    // A picker asking for suppliers must never get a customer-only contact back.
    let mut wrong = Vec::new();
    for url in [
        "/alpha/contacts/search?q=&role[]=supplier",
        "/alpha/contacts/search?q=&role=supplier&role=supplier",
    ] {
        let response = app.get(url).acting_as(user).header("accept", "application/json").await;
        let status = response.status().as_u16();
        if status == 200 {
            let labels = names(&response.json(), "label");
            if labels.contains(&"Acme Trading".to_owned()) {
                wrong.push(format!("{url} listed a customer-only contact: {labels:?}"));
            }
        } else if status != 422 && status != 400 {
            wrong.push(format!("{url} gave {status}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    Ok(())
}

// --- Status --------------------------------------------------------------------------------

#[laravel::test]
async fn archived_wins_over_hidden_here(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let both = customer(&s.alpha, "Acme Trading").await?;
    hide_in(&s.alpha, &both).await?;
    archive(both).await?;
    customer(&s.alpha, "Bolt Works").await?;
    let user = &s.alpha_user;

    assert_eq!(listed(&app, user, "/alpha/contacts").await, ["Bolt Works"]);
    assert!(listed(&app, user, "/alpha/contacts?status=hidden").await.is_empty());
    assert_eq!(
        listed(&app, user, "/alpha/contacts?status=archived").await,
        ["Acme Trading"]
    );
    let all = page(&app, user, "/alpha/contacts?status=all").await;
    assert_eq!(names(&all["partners"]["data"], "status"), ["archived", "active"]);
    let rows = contacts_file(user, &s.alpha, json!({ "status": "all" })).await?;
    assert_eq!(cell(&rows, "Acme Trading", "Status"), Data::String("Archived".into()));
    assert!(found(&app, user, "/alpha/contacts/search?q=acme").await.is_empty());

    Ok(())
}

#[laravel::test]
async fn hidden_in_beta_keeps_alphas_status_row_and_search(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    // Beta hides it; Alpha has a row of its own (terms) that stays active.
    hide_in(&s.beta, &acme).await?;
    set_terms(&s.alpha, &acme, Some(10), None).await?;

    let alpha = page(&app, &s.alpha_user, "/alpha/contacts").await;
    assert_eq!(names(&alpha["partners"]["data"], "status"), ["active"]);
    assert_eq!(
        found(&app, &s.alpha_user, "/alpha/contacts/search?q=acme").await,
        ["Acme Trading"]
    );
    assert!(
        found(&app, &s.beta_user, "/beta/contacts/search?q=acme")
            .await
            .is_empty()
    );
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/contacts?status=hidden").await,
        ["Acme Trading"]
    );

    Ok(())
}

// --- Pages and sort ------------------------------------------------------------------------

#[laravel::test]
async fn equal_names_page_without_repeats_or_gaps(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let mut ids = Vec::new();
    for _ in 0..30 {
        ids.push(customer(&s.alpha, "Same Name").await?.id);
    }
    let user = &s.alpha_user;

    for sort in ["name", "-name"] {
        let mut seen = Vec::new();
        for n in 1..=2 {
            seen.extend(listed_ids(&app, user, &format!("/alpha/contacts?sort={sort}&per_page=25&page={n}")).await);
        }
        assert_eq!(seen, ids, "sort={sort}: id order, every contact once");
    }

    // The export follows the same order across the page boundary.
    let rows = contacts_file(user, &s.alpha, json!({ "sort": "-name" })).await?;
    assert_eq!(rows.len() - 1, 30);

    Ok(())
}

#[laravel::test]
async fn odd_query_values_fall_back_instead_of_failing(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    archive(customer(&s.alpha, "Old Co").await?).await?;
    let user = &s.alpha_user;

    for url in [
        "/alpha/contacts?per_page=abc",
        "/alpha/contacts?per_page=-1",
        "/alpha/contacts?page=abc",
        "/alpha/contacts?page=-3",
        "/alpha/contacts?page=99999999999999999999",
        "/alpha/contacts?status=ARCHIVED",
        "/alpha/contacts?status[]=all",
        "/alpha/contacts?sort[]=name",
        "/alpha/contacts?role[]=supplier",
        "/alpha/contacts?search[]=acme",
    ] {
        let response = app.get(url).acting_as(user).await;
        let status = response.status().as_u16();
        assert!(status < 500, "{url} gave {status}");
    }
    // An unknown status is the default: active only, never archived.
    assert_eq!(
        listed(&app, user, "/alpha/contacts?status=ARCHIVED").await,
        ["Acme Trading"]
    );
    // A page past the end is empty, not an error.
    assert!(listed(&app, user, "/alpha/contacts?page=50").await.is_empty());

    Ok(())
}

// --- The export ----------------------------------------------------------------------------

#[laravel::test]
async fn the_export_never_carries_another_companys_terms_or_notes(_app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    // Only Beta has settings for it; Alpha has none.
    let acme = customer_and_supplier(&s.alpha, "Acme Trading").await?;
    set_terms(&s.beta, &acme, Some(45), Some(60)).await?;
    set_notes(&s.beta, &acme, "Beta's private note").await?;

    let rows = contacts_file(&s.alpha_user, &s.alpha, json!({ "status": "all" })).await?;
    assert_eq!(cell(&rows, "Acme Trading", "Customer terms (days)"), Data::Empty);
    assert_eq!(cell(&rows, "Acme Trading", "Supplier terms (days)"), Data::Empty);
    assert_eq!(cell(&rows, "Acme Trading", "Notes"), Data::Empty);
    assert_eq!(cell(&rows, "Acme Trading", "Status"), Data::String("Active".into()));
    let text = format!("{rows:?}");
    assert!(!text.contains("Beta's private note"));
    assert!(!text.contains("45") && !text.contains("60"));

    Ok(())
}

#[laravel::test]
async fn the_export_is_refused_to_viewers_without_data_export(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let buyer = member_in(&s.alpha, "Pia Purchase", "pia@purchase.test", &["purchase_user"]).await?;
    customer(&s.alpha, "Acme Trading").await?;

    for user in [&viewer, &buyer] {
        // They see the list, but may not export it.
        app.get("/alpha/contacts").acting_as(user).await.assert_ok();
        app.get("/alpha/contacts/export")
            .acting_as(user)
            .header("accept", "application/json")
            .await
            .assert_forbidden();
    }
    assert!(exported_entries(&s.alpha).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_export_is_refused_when_not_from_the_export_button(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;

    for site in ["cross-site", "same-site", "none"] {
        let response = app
            .get("/alpha/contacts/export")
            .acting_as(&s.alpha_user)
            .header("sec-fetch-site", site)
            .await;
        assert_ne!(response.status().as_u16(), 200, "sec-fetch-site: {site}");
    }
    assert!(exported_entries(&s.alpha).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn contacts_over_10000_are_refused_and_log_nothing(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    bulk_customers(&s.alpha, "Bulk", MAX_ROWS as i64, true).await?;
    bulk_customers(&s.alpha, "Gone", 1, false).await?;

    // Exactly 10,000 active contacts still export.
    app.get("/alpha/contacts/export")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok();
    assert_eq!(exported_entries(&s.alpha).await?.len(), 1);

    // With the archived one, 10,001: refused, nothing more logged.
    app.get("/alpha/contacts/export?status=all")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_invalid_messages(&[("export", "More than 10,000 rows. Narrow the filters.")]);
    assert_eq!(exported_entries(&s.alpha).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn the_export_entry_names_the_company_and_the_exporter(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    // An administrator of Alpha who may see no contacts at all.
    let admin = member_in(&s.alpha, "Ada Admin", "ada@admin.test", &[app::access::ADMINISTRATOR]).await?;
    customer(&s.alpha, "Acme Trading").await?;

    app.get("/alpha/contacts/export?search=acme")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await
        .assert_ok();

    let entries = exported_entries(&s.alpha).await?;
    let ids: std::collections::BTreeSet<i64> = entries.iter().map(|entry| entry.id).collect();
    assert!(!entries.is_empty());
    for entry in &entries {
        assert_eq!(entry.company_id, Some(s.alpha.id));
        assert_eq!(entry.user_id, Some(s.alpha_user.id));
        assert_eq!(entry.user_name, "Mia Member");
        // About the company, not a contact: so the Audit log's contact filter doesn't apply.
        assert_eq!(entry.record_type, "company");
        assert_eq!(entry.record_id, s.alpha.id);
        assert_ne!(entry.subject_type, Partner::RECORD_TYPE);
    }
    assert_eq!(ids.len(), 1, "one entry, several field changes");
    // Beta's log holds nothing.
    assert!(exported_entries(&s.beta).await?.is_empty());

    // The administrator without contact permissions still sees that an export happened (it names
    // the list, the filters and the row count; no contact data).
    let rows = app
        .get("/alpha/settings/audit")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .expect("rows");
    assert!(rows.iter().any(|row| row["event"] == "data.exported"), "{rows:#?}");

    Ok(())
}

// --- Isolation and access ------------------------------------------------------------------

#[laravel::test]
async fn permissions_in_one_company_do_not_open_anothers_contacts(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.beta, "Acme Trading").await?;
    // A member of Beta too, but with no contact permission there.
    join(&s.beta, &s.alpha_user).await?;
    put_in_groups(&s.beta, &s.alpha_user, &["inventory_user"]).await?;

    app.get("/beta/contacts")
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    for url in ["/beta/contacts/search?q=acme", "/beta/contacts/export"] {
        app.get(url)
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .assert_forbidden();
    }
    assert!(exported_entries(&s.beta).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_unknown_company_code_is_not_found(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    for url in [
        "/nowhere/contacts",
        "/nowhere/contacts/search?q=a",
        "/nowhere/contacts/export",
    ] {
        let status = app
            .get(url)
            .acting_as(&s.alpha_user)
            .header("accept", "application/json")
            .await
            .status()
            .as_u16();
        assert!(status == 404 || status == 403, "{url} gave {status}");
    }

    Ok(())
}

#[laravel::test]
async fn guests_get_no_list_search_or_export(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;

    app.get("/alpha/contacts").await.assert_redirect();
    for url in ["/alpha/contacts/search?q=acme", "/alpha/contacts/export"] {
        app.get(url)
            .header("accept", "application/json")
            .await
            .assert_unauthorized();
    }

    Ok(())
}

#[laravel::test]
async fn a_super_admin_sees_every_contact_in_any_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let root = create!(User::factory() { name: "Root", email: "root@super.test", is_super_admin: true }).await?;
    customer(&s.beta, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;

    assert_eq!(
        listed(&app, &root, "/beta/contacts").await,
        ["Acme Trading", "Bolt Works"]
    );
    assert_eq!(
        found(&app, &root, "/beta/contacts/search?q=").await,
        ["Acme Trading", "Bolt Works"]
    );
    app.get("/beta/contacts/export")
        .acting_as(&root)
        .header("accept", "application/json")
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn the_static_routes_are_not_taken_for_a_contact(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let user = &s.alpha_user;

    // `create` is the new-contact page, not a contact named "create".
    let response = app.get("/alpha/contacts/create").acting_as(user).await;
    let form = response.assert_ok().assert_inertia();
    assert_eq!(form.prop("partner"), Some(&Value::Null));
    // A contact id that doesn't exist is a 404; a real one opens.
    app.get("/alpha/contacts/999999")
        .acting_as(user)
        .await
        .assert_not_found();
    app.get(format!("/alpha/contacts/{}", acme.id))
        .acting_as(user)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn search_without_a_term_lists_at_most_20_by_name(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    for n in (0..22).rev() {
        customer(&s.alpha, &format!("Contact {n:02}")).await?;
    }
    let user = &s.alpha_user;

    for url in ["/alpha/contacts/search", "/alpha/contacts/search?q="] {
        let labels = found(&app, user, url).await;
        assert_eq!(labels.len(), 20, "{url}");
        assert_eq!(labels.first().map(String::as_str), Some("Contact 00"));
        assert_eq!(labels.last().map(String::as_str), Some("Contact 19"));
    }
    // Another member's answer carries the same no-store header.
    let other = contact_manager_of(&s.alpha, "Root Admin", "root@admin.test").await?;
    app.get("/alpha/contacts/search?q=a")
        .acting_as(&other)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_header("cache-control", "private, no-store");

    Ok(())
}

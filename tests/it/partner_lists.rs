//! Contacts list, export and search (Sprint 9, slice 4).

use crate::support::{
    TwoCompanies, assert_cannot_reach, customer, customer_and_supplier, member_in, put_in_groups, read_sheet,
    set_terms, supplier, two_companies,
};
use app::export;
use app::http::handlers::partner_exports;
use app::http::handlers::partners::PartnerFilters;
use app::models::{AuditLog, Company, CompanyPartner, Partner, User};
use calamine::Data;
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

/// Sets the shared tax id, email and phone, as a save through the model.
async fn with_details(
    partner: Partner,
    tax_id: Option<&str>,
    email: Option<&str>,
    phone: Option<&str>,
) -> laravel::Result<Partner> {
    let mut partner = partner;
    app::audit::transaction(async || {
        update!(partner {
            tax_id: tax_id,
            email: email,
            phone: phone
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

/// Hides the contact in `company` (its settings row turns inactive).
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

/// The list page as `user` sees it.
async fn page(app: &Application, user: &User, url: &str) -> Value {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let mut props = json!({});
    for key in ["partners", "filters", "roles", "canCreate"] {
        props[key] = page.prop(key).cloned().unwrap_or(Value::Null);
    }
    props
}

/// The contact names on the list page, in page order.
async fn listed(app: &Application, user: &User, url: &str) -> Vec<String> {
    names(&page(app, user, url).await["partners"]["data"], "name")
}

fn names(rows: &Value, key: &str) -> Vec<String> {
    rows.as_array()
        .expect("a list")
        .iter()
        .map(|row| row[key].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The contact search as `user` sees it, asking for JSON like the pickers and ⌘K do.
async fn search(app: &Application, user: &User, url: &str) -> Vec<Value> {
    let response = app.get(url).acting_as(user).header("accept", "application/json").await;
    response.assert_ok();
    response.json().as_array().cloned().expect("a list of options")
}

async fn found(app: &Application, user: &User, code: &str, q: &str) -> Vec<String> {
    let url = format!("/{code}/contacts/search?q={}", q.replace(' ', "%20"));
    names(&Value::Array(search(app, user, &url).await), "label")
}

async fn status(app: &Application, user: &User, url: &str) -> u16 {
    app.get(url)
        .acting_as(user)
        .header("accept", "application/json")
        .await
        .status()
        .as_u16()
}

fn filters(query: Value) -> PartnerFilters {
    serde_json::from_value(query).expect("contact filters")
}

/// The Contacts export's rows as `user` gets them in `company`, header first.
async fn contacts_file(user: &User, company: &Company, query: Value) -> laravel::Result<Vec<Vec<Data>>> {
    let sheet = partner_exports::sheet(user, company, &filters(query)).await?;
    let bytes = export::workbook(&sheet, &export::timezone(company))?;
    Ok(read_sheet(&bytes))
}

fn first_column(rows: &[Vec<Data>]) -> Vec<String> {
    rows[1..].iter().map(|row| row[0].to_string()).collect()
}

/// The cell under `header` in the data row whose Name is `name`.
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

// --- The list ------------------------------------------------------------------------------

#[laravel::test]
async fn the_list_searches_name_tax_id_email_and_phone(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    with_details(
        acme,
        Some("123-456-789 000"),
        Some("sales@acme.ph"),
        Some("+63 2 8123 4567"),
    )
    .await?;
    let bolts = supplier(&s.beta, "Bolt Works").await?;
    with_details(
        bolts,
        Some("987.654.321"),
        Some("orders@boltworks.com"),
        Some("0917 555 0101"),
    )
    .await?;

    let user = &s.alpha_user;
    assert_eq!(
        listed(&app, user, "/alpha/contacts").await,
        ["Acme Trading", "Bolt Works"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?search=acme").await,
        ["Acme Trading"]
    );
    // The tax id ignores punctuation either way.
    assert_eq!(
        listed(&app, user, "/alpha/contacts?search=123456789000").await,
        ["Acme Trading"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?search=987-654").await,
        ["Bolt Works"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?search=ORDERS@").await,
        ["Bolt Works"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?search=8123").await,
        ["Acme Trading"]
    );
    assert!(listed(&app, user, "/alpha/contacts?search=nothing").await.is_empty());
    // Wildcards match only themselves.
    assert!(listed(&app, user, "/alpha/contacts?search=%25").await.is_empty());

    // A search longer than 100 characters is cut, not dropped (which would list everything).
    let long = format!("acme{}", "x".repeat(200));
    assert!(
        listed(&app, user, &format!("/alpha/contacts?search={long}"))
            .await
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn rows_carry_roles_tax_id_email_phone_owner_and_status(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer_and_supplier(&s.beta, "Acme Trading").await?;
    let acme = with_details(acme, Some("123-456"), Some("sales@acme.ph"), Some("0917")).await?;

    let props = page(&app, &s.alpha_user, "/alpha/contacts").await;
    assert_eq!(
        props["partners"]["data"][0],
        json!({
            "id": acme.id,
            "name": "Acme Trading",
            "roles": ["customer", "supplier"],
            "taxId": "123-456",
            "email": "sales@acme.ph",
            "phone": "0917",
            "owner": "Beta",
            "status": "active",
        })
    );
    assert_eq!(
        props["roles"],
        json!([{ "value": "customer", "label": "Customer" }, { "value": "supplier", "label": "Supplier" }])
    );
    assert_eq!(props["canCreate"], true);

    Ok(())
}

#[laravel::test]
async fn the_role_filter_keeps_customers_or_suppliers(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;
    customer_and_supplier(&s.alpha, "Cebu Hardware").await?;

    let user = &s.alpha_user;
    assert_eq!(
        listed(&app, user, "/alpha/contacts?role=customer").await,
        ["Acme Trading", "Cebu Hardware"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?role=supplier").await,
        ["Bolt Works", "Cebu Hardware"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?role=nobody").await,
        ["Acme Trading", "Bolt Works", "Cebu Hardware"]
    );

    Ok(())
}

#[laravel::test]
async fn a_sales_user_never_sees_a_supplier_only_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_manager"]).await?;
    customer(&s.alpha, "Acme Trading").await?;
    let bolts = supplier(&s.alpha, "Bolt Works").await?;
    with_details(bolts, Some("BW-1"), Some("orders@boltworks.com"), None).await?;
    customer_and_supplier(&s.alpha, "Cebu Hardware").await?;

    assert_eq!(
        listed(&app, &sales, "/alpha/contacts").await,
        ["Acme Trading", "Cebu Hardware"]
    );
    assert_eq!(
        listed(&app, &sales, "/alpha/contacts?role=supplier").await,
        ["Cebu Hardware"]
    );
    assert_eq!(
        listed(&app, &sales, "/alpha/contacts?status=all&search=bolt").await,
        Vec::<String>::new()
    );
    // Only the roles the user may view are offered as a filter.
    assert_eq!(
        page(&app, &sales, "/alpha/contacts").await["roles"],
        json!([{ "value": "customer", "label": "Customer" }])
    );

    assert!(found(&app, &sales, "alpha", "bolt").await.is_empty());
    assert!(found(&app, &sales, "alpha", "BW-1").await.is_empty());
    assert!(found(&app, &sales, "alpha", "orders@boltworks.com").await.is_empty());
    assert_eq!(
        found(&app, &sales, "alpha", "").await,
        ["Acme Trading", "Cebu Hardware"]
    );
    assert_eq!(found(&app, &sales, "alpha", "&role=supplier").await, ["Cebu Hardware"]);

    let rows = contacts_file(&sales, &s.alpha, json!({ "status": "all" })).await?;
    assert_eq!(first_column(&rows), ["Acme Trading", "Cebu Hardware"]);

    Ok(())
}

#[laravel::test]
async fn the_status_filter_shows_active_hidden_here_archived_or_all(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    let hidden = customer(&s.alpha, "Bolt Works").await?;
    hide_in(&s.alpha, &hidden).await?;
    let archived = customer(&s.alpha, "Cebu Hardware").await?;
    archive(archived).await?;
    // Hidden only in Beta: Alpha still lists it as active.
    let hidden_in_beta = customer(&s.alpha, "Davao Supply").await?;
    hide_in(&s.beta, &hidden_in_beta).await?;

    let user = &s.alpha_user;
    assert_eq!(
        listed(&app, user, "/alpha/contacts").await,
        ["Acme Trading", "Davao Supply"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?status=active").await,
        ["Acme Trading", "Davao Supply"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?status=hidden").await,
        ["Bolt Works"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?status=archived").await,
        ["Cebu Hardware"]
    );
    assert_eq!(
        listed(&app, user, "/alpha/contacts?status=all").await,
        ["Acme Trading", "Bolt Works", "Cebu Hardware", "Davao Supply"]
    );
    let all = page(&app, user, "/alpha/contacts?status=all").await;
    assert_eq!(
        names(&all["partners"]["data"], "status"),
        ["active", "hidden", "archived", "active"]
    );

    // Beta sees its own flags, not Alpha's.
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/contacts?status=hidden").await,
        ["Davao Supply"]
    );
    assert_eq!(
        listed(&app, &s.beta_user, "/beta/contacts").await,
        ["Acme Trading", "Bolt Works"]
    );

    Ok(())
}

#[laravel::test]
async fn the_list_sorts_by_name_and_pages_by_25_50_or_100(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    for n in 0..60 {
        customer(&s.alpha, &format!("Contact {n:02}")).await?;
    }

    let user = &s.alpha_user;
    let first = page(&app, user, "/alpha/contacts?per_page=25").await;
    assert_eq!(first["partners"]["per_page"], 25);
    assert_eq!(first["partners"]["total"], 60);
    assert_eq!(first["partners"]["last_page"], 3);
    let rows = names(&first["partners"]["data"], "name");
    assert_eq!(rows.first().map(String::as_str), Some("Contact 00"));
    assert_eq!(rows.len(), 25);
    // Links are relative and keep the filters.
    for link in first["partners"]["links"].as_array().expect("links") {
        if let Some(url) = link["url"].as_str() {
            assert!(url.starts_with("/alpha/contacts?"), "{url}");
            assert!(url.contains("per_page=25"), "{url}");
        }
    }

    let reversed = listed(&app, user, "/alpha/contacts?sort=-name&per_page=25&page=3").await;
    assert_eq!(reversed.len(), 10);
    assert_eq!(reversed.last().map(String::as_str), Some("Contact 00"));
    assert_eq!(reversed.first().map(String::as_str), Some("Contact 09"));

    for (url, size) in [
        ("/alpha/contacts?per_page=100", 100),
        ("/alpha/contacts?per_page=7", 50),
        ("/alpha/contacts", 50),
    ] {
        assert_eq!(page(&app, user, url).await["partners"]["per_page"], size, "{url}");
    }
    // An unknown sort falls back to name.
    assert_eq!(
        listed(&app, user, "/alpha/contacts?sort=tax_id")
            .await
            .first()
            .map(String::as_str),
        Some("Contact 00")
    );

    Ok(())
}

#[laravel::test]
async fn the_list_needs_a_view_permission_and_new_contact_a_create_one(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock = member_in(&s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_manager"]).await?;
    let viewer = member_in(&s.alpha, "Vic Viewer", "vic@viewer.test", &["viewer"]).await?;
    let buyer = member_in(&s.alpha, "Pia Purchase", "pia@purchase.test", &["purchase_user"]).await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;

    app.get("/alpha/contacts").acting_as(&stock).await.assert_forbidden();

    let seen = page(&app, &viewer, "/alpha/contacts").await;
    assert_eq!(names(&seen["partners"]["data"], "name"), ["Acme Trading", "Bolt Works"]);
    assert_eq!(seen["canCreate"], false);

    let bought = page(&app, &buyer, "/alpha/contacts").await;
    assert_eq!(names(&bought["partners"]["data"], "name"), ["Bolt Works"]);
    assert_eq!(bought["canCreate"], true);

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_user_cannot_reach_betas_list_search_or_export(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.beta, "Acme Trading").await?;

    for url in [
        "/beta/contacts",
        "/beta/contacts/search?q=acme",
        "/beta/contacts/export",
    ] {
        assert_cannot_reach(&app, &s.alpha_user, url).await;
        let status = status(&app, &s.alpha_user, url).await;
        assert!(status == 403 || status == 404, "{url} gave {status}");
    }

    Ok(())
}

// --- The export ----------------------------------------------------------------------------

#[laravel::test]
async fn the_export_has_the_pages_rows_in_the_pages_order(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    for n in 0..30 {
        customer(&s.alpha, &format!("Widget Co {n:02}")).await?;
    }
    customer(&s.alpha, "Gadget Co").await?;

    let mut on_pages = Vec::new();
    for n in 1..=2 {
        let url = format!("/alpha/contacts?search=widget&sort=-name&per_page=25&page={n}");
        on_pages.extend(listed(&app, &s.alpha_user, &url).await);
    }
    assert_eq!(on_pages.len(), 30);

    let rows = contacts_file(&s.alpha_user, &s.alpha, json!({ "search": "widget", "sort": "-name" })).await?;
    assert_eq!(first_column(&rows), on_pages);

    Ok(())
}

#[laravel::test]
async fn the_export_carries_this_companys_terms_and_notes_only(_app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer_and_supplier(&s.beta, "Acme Trading").await?;
    let acme = with_details(acme, Some("123-456"), Some("sales@acme.ph"), Some("0917")).await?;
    set_terms(&s.alpha, &acme, Some(30), Some(15)).await?;
    set_notes(&s.alpha, &acme, "Alpha's note").await?;
    set_terms(&s.beta, &acme, Some(60), None).await?;
    set_notes(&s.beta, &acme, "Beta's secret").await?;
    hide_in(&s.beta, &customer(&s.beta, "Bolt Works").await?).await?;

    let rows = contacts_file(&s.alpha_user, &s.alpha, json!({})).await?;
    let headers: Vec<String> = rows[0].iter().map(ToString::to_string).collect();
    assert_eq!(
        headers,
        [
            "Name",
            "Customer",
            "Supplier",
            "Tax ID",
            "Email",
            "Phone",
            "Address",
            "Owner",
            "Customer terms (days)",
            "Supplier terms (days)",
            "Notes",
            "Status",
        ]
    );
    assert_eq!(first_column(&rows), ["Acme Trading", "Bolt Works"]);
    assert_eq!(cell(&rows, "Acme Trading", "Customer"), Data::String("Yes".into()));
    assert_eq!(cell(&rows, "Acme Trading", "Supplier"), Data::String("Yes".into()));
    assert_eq!(cell(&rows, "Acme Trading", "Tax ID"), Data::String("123-456".into()));
    assert_eq!(cell(&rows, "Acme Trading", "Owner"), Data::String("Beta".into()));
    assert_eq!(cell(&rows, "Acme Trading", "Customer terms (days)"), Data::Float(30.0));
    assert_eq!(cell(&rows, "Acme Trading", "Supplier terms (days)"), Data::Float(15.0));
    assert_eq!(
        cell(&rows, "Acme Trading", "Notes"),
        Data::String("Alpha's note".into())
    );
    // Hidden in Beta only: active in Alpha's file.
    assert_eq!(cell(&rows, "Bolt Works", "Status"), Data::String("Active".into()));
    assert_eq!(cell(&rows, "Bolt Works", "Supplier"), Data::String("No".into()));
    assert_eq!(cell(&rows, "Bolt Works", "Notes"), Data::Empty);
    let text = format!("{rows:?}");
    assert!(!text.contains("Beta's secret"), "Beta's notes never reach Alpha's file");
    assert!(!text.contains("60"), "Beta's terms never reach Alpha's file");

    let beta = contacts_file(&s.beta_user, &s.beta, json!({ "status": "all" })).await?;
    assert_eq!(cell(&beta, "Acme Trading", "Customer terms (days)"), Data::Float(60.0));
    assert_eq!(cell(&beta, "Acme Trading", "Supplier terms (days)"), Data::Empty);
    assert_eq!(
        cell(&beta, "Acme Trading", "Notes"),
        Data::String("Beta's secret".into())
    );
    assert_eq!(cell(&beta, "Bolt Works", "Status"), Data::String("Hidden here".into()));

    Ok(())
}

#[laravel::test]
async fn exporting_downloads_the_file_and_writes_data_exported(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Bolt Works").await?;

    let response = app
        .get("/alpha/contacts/export?search=acme&role=customer&status=all&sort=-name")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await;
    response
        .assert_ok()
        .assert_header("cache-control", "no-store")
        .assert_header_contains("content-type", "spreadsheetml")
        .assert_header_contains("content-disposition", "contacts-alpha-");

    let entries = AuditLog::query()
        .filter(AuditLog::event.eq("data.exported"))
        .get()
        .await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].company_id, Some(s.alpha.id));
    let changes: Vec<(String, Option<String>)> = entries[0]
        .changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.new.clone()))
        .collect();
    assert_eq!(
        changes,
        [
            ("List".to_owned(), Some("Contacts".to_owned())),
            (
                "Filters".to_owned(),
                Some("Search \"acme\"; Role Customer; Status All; sorted by Name (Z–A)".to_owned())
            ),
            ("Rows".to_owned(), Some("1".to_owned())),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_export_is_refused_without_data_export_or_a_view_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sales = member_in(&s.alpha, "Sal Sales", "sal@sales.test", &["sales_own"]).await?;
    let stock = member_in(&s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_manager"]).await?;
    customer(&s.alpha, "Acme Trading").await?;

    for user in [&sales, &stock] {
        app.get("/alpha/contacts/export")
            .acting_as(user)
            .header("accept", "application/json")
            .await
            .assert_forbidden();
    }
    // Not from the Export button: a plain link from another site.
    let manager = member_in(&s.alpha, "Max Manager", "max@manager.test", &["sales_manager"]).await?;
    app.get("/alpha/contacts/export")
        .acting_as(&manager)
        .header("sec-fetch-site", "cross-site")
        .await
        .assert_forbidden();
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::event.eq("data.exported"))
            .count()
            .await?,
        0
    );

    Ok(())
}

// --- The search ----------------------------------------------------------------------------

#[laravel::test]
async fn search_finds_name_tax_id_and_email_with_an_exact_match_first(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let acme = with_details(acme, Some("123-456-789 000"), Some("sales@acme.ph"), None).await?;
    let early = customer(&s.alpha, "Aardvark 123456789000 Imports").await?;
    with_details(early, None, Some("aardvark@sales.ph"), None).await?;
    let mail = customer(&s.alpha, "Abaca sales@acme.ph Mills").await?;
    with_details(mail, Some("555"), None, None).await?;

    let user = &s.alpha_user;
    assert_eq!(
        found(&app, user, "alpha", "123456789000").await,
        ["Acme Trading", "Aardvark 123456789000 Imports"]
    );
    assert_eq!(found(&app, user, "alpha", "123.456").await, ["Acme Trading"]);
    assert_eq!(
        found(&app, user, "alpha", "SALES@ACME.PH").await,
        ["Acme Trading", "Abaca sales@acme.ph Mills"]
    );
    assert_eq!(
        found(&app, user, "alpha", "aardvark").await,
        ["Aardvark 123456789000 Imports"]
    );
    assert_eq!(
        found(&app, user, "alpha", "a").await,
        [
            "Aardvark 123456789000 Imports",
            "Abaca sales@acme.ph Mills",
            "Acme Trading"
        ]
    );

    // The option the picker reads: id, name, and the tax id (else the email) as the second line.
    assert_eq!(
        search(&app, user, "/alpha/contacts/search?q=acme%20trading").await,
        [json!({ "value": acme.id, "label": "Acme Trading", "description": "123-456-789 000" })]
    );

    Ok(())
}

#[laravel::test]
async fn search_leaves_out_archived_and_hidden_contacts_and_honours_role(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;
    supplier(&s.alpha, "Acme Bolts").await?;
    customer_and_supplier(&s.alpha, "Acme Both").await?;
    archive(customer(&s.alpha, "Acme Old").await?).await?;
    hide_in(&s.alpha, &customer(&s.alpha, "Acme Hidden").await?).await?;

    let user = &s.alpha_user;
    assert_eq!(
        found(&app, user, "alpha", "acme").await,
        ["Acme Bolts", "Acme Both", "Acme Trading"]
    );
    assert_eq!(
        found(&app, user, "alpha", "acme&role=customer").await,
        ["Acme Both", "Acme Trading"]
    );
    assert_eq!(
        found(&app, user, "alpha", "acme&role=supplier").await,
        ["Acme Bolts", "Acme Both"]
    );
    assert!(found(&app, user, "alpha", "acme&role=nobody").await.is_empty());
    // Hidden only in Alpha: Beta finds it.
    assert_eq!(
        found(&app, &s.beta_user, "beta", "acme").await,
        ["Acme Bolts", "Acme Both", "Acme Hidden", "Acme Trading"]
    );

    Ok(())
}

#[laravel::test]
async fn search_gives_at_most_20_and_is_never_cached(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    for n in (0..25).rev() {
        customer(&s.alpha, &format!("Contact {n:02}")).await?;
    }

    let response = app
        .get("/alpha/contacts/search?q=contact&limit=100")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await;
    response
        .assert_ok()
        .assert_json_count(20)
        .assert_json_path("0.label", "Contact 00")
        .assert_header("cache-control", "private, no-store");
    assert_eq!(found(&app, &s.alpha_user, "alpha", "").await.len(), 20);

    Ok(())
}

#[laravel::test]
async fn search_needs_sign_in_and_a_view_permission(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let stock = member_in(&s.alpha, "Ivy Inventory", "ivy@inventory.test", &["inventory_manager"]).await?;
    customer(&s.alpha, "Acme Trading").await?;

    app.get("/alpha/contacts/search?q=acme")
        .header("accept", "application/json")
        .await
        .assert_unauthorized();
    app.get("/alpha/contacts/search?q=acme")
        .acting_as(&stock)
        .header("accept", "application/json")
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_search_route_is_not_taken_for_a_contact(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    customer(&s.alpha, "Acme Trading").await?;

    // A JSON list of options, not the contact page (`{partner}` = "search").
    let options = search(&app, &s.alpha_user, "/alpha/contacts/search").await;
    assert_eq!(names(&Value::Array(options), "label"), ["Acme Trading"]);
    let export = app
        .get("/alpha/contacts/export")
        .acting_as(&s.alpha_user)
        .header("accept", "application/json")
        .await;
    export
        .assert_ok()
        .assert_header_contains("content-type", "spreadsheetml");

    Ok(())
}

// --- Terms of a role the contact lost ------------------------------------------------------

async fn set_roles(partner: &mut Partner, is_customer: bool, is_supplier: bool) -> laravel::Result<()> {
    app::audit::transaction(async || {
        update!(partner {
            is_customer: is_customer,
            is_supplier: is_supplier
        })
        .await?;
        Ok(())
    })
    .await
}

/// The contact page's `settings` terms in `company`, as `user` sees them.
async fn page_terms(app: &Application, user: &User, code: &str, partner: &Partner) -> (Value, Value) {
    let response = app
        .get(format!("/{code}/contacts/{}", partner.id))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    let settings = page.prop("settings").cloned().expect("settings");
    (
        settings["customerPaymentDays"].clone(),
        settings["supplierPaymentDays"].clone(),
    )
}

#[laravel::test]
async fn terms_of_a_role_the_contact_lost_stay_stored_but_never_show(app: Application) -> laravel::Result<()> {
    let s = contact_managers().await?;
    let mut acme = customer_and_supplier(&s.alpha, "Acme Trading").await?;
    set_terms(&s.alpha, &acme, Some(30), Some(15)).await?;
    let user = &s.alpha_user;
    assert_eq!(page_terms(&app, user, "alpha", &acme).await, (json!(30), json!(15)));

    set_roles(&mut acme, false, true).await?;
    assert_eq!(page_terms(&app, user, "alpha", &acme).await, (Value::Null, json!(15)));
    let rows = contacts_file(user, &s.alpha, json!({})).await?;
    assert_eq!(cell(&rows, "Acme Trading", "Customer terms (days)"), Data::Empty);
    assert_eq!(cell(&rows, "Acme Trading", "Supplier terms (days)"), Data::Float(15.0));
    let stored = CompanyPartner::query()
        .filter(CompanyPartner::company_id.eq(s.alpha.id) & CompanyPartner::partner_id.eq(acme.id))
        .first_or_fail()
        .await?;
    assert_eq!(stored.customer_payment_days, Some(30), "kept, only hidden");

    // A customer only now: the supplier terms hide, the customer terms show again.
    set_roles(&mut acme, true, false).await?;
    assert_eq!(page_terms(&app, user, "alpha", &acme).await, (json!(30), Value::Null));
    let rows = contacts_file(user, &s.alpha, json!({})).await?;
    assert_eq!(cell(&rows, "Acme Trading", "Customer terms (days)"), Data::Float(30.0));
    assert_eq!(cell(&rows, "Acme Trading", "Supplier terms (days)"), Data::Empty);

    Ok(())
}

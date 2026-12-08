use crate::support;

use std::collections::BTreeMap;

use crate::support::{assert_cannot_reach, cell_format, join, put_in_groups, read_sheet, two_companies};
use app::access::{self, Permission};
use app::audit::{self, Record};
use app::export::{self, Cell, MAX_ROWS};
use app::http::handlers::settings::audit_logs::Visible;
use app::http::handlers::settings::{audit_exports, group_exports, user_exports};
use app::models::{AuditLog, Company, CompanyProduct, Group, User};
use calamine::Data;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const EXPORTS: [&str; 3] = [
    "settings/users/export",
    "settings/groups/export",
    "settings/audit/export",
];

/// An Alpha or Beta Administrator: Users, Groups and the Audit log, plus `data:export`.
async fn admin_of(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let admin = create!(User::factory() { name: name, email: email }).await?;
    join(company, &admin).await?;
    put_in_groups(company, &admin, &[access::ADMINISTRATOR]).await?;
    Ok(admin)
}

/// A list's filters as its export reads them from the query string.
fn filters<T: DeserializeOwned>(query: Value) -> T {
    serde_json::from_value(query).expect("valid filters")
}

fn text(cell: &Cell) -> &str {
    match cell {
        Cell::Text(text) => text,
        Cell::Empty => "",
        other => panic!("expected text, got {other:?}"),
    }
}

/// The text of one column of the sheet's rows, in order.
fn column(rows: &[Vec<Cell>], index: usize) -> Vec<String> {
    rows.iter().map(|row| text(&row[index]).to_owned()).collect()
}

/// The values of one field of a list page's rows, across every page (following its next page
/// links, numbered or cursor), in page order.
async fn page_rows(app: &Application, user: &User, url: &str, rows: &str, field: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut url = url.to_owned();
    loop {
        let response = app.get(&url).acting_as(user).await.assert_inertia();
        let data = response
            .prop(&format!("{rows}.data"))
            .and_then(Value::as_array)
            .cloned()
            .expect("a page of rows");
        values.extend(
            data.iter()
                .map(|row| row[field].as_str().unwrap_or_default().to_owned()),
        );
        match response.prop(&format!("{rows}.next_page_url")).and_then(Value::as_str) {
            Some(next) => url = next[next.find("/alpha/").expect("a company path")..].to_owned(),
            None => return values,
        }
    }
}

/// A System entry on the company record, labelled so tests can find it.
async fn system_entry(company: &Company, label: &str) -> laravel::Result<()> {
    audit::change(
        Record::new("company", company.id, label, Some(company.id)),
        "updated",
        "Name",
        Some("Old".into()),
        Some("New".into()),
    )
    .await
}

async fn exported_entries(company: &Company) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::company_id.eq(company.id) & AuditLog::event.eq("data.exported"))
        .order_by(AuditLog::id)
        .get()
        .await
}

async fn set_overrides(company: &Company, user: &User, overrides: &[(Permission, bool)]) -> laravel::Result<()> {
    let overrides: BTreeMap<Permission, bool> = overrides.iter().copied().collect();
    audit::transaction(async || access::set_overrides(company, user, &overrides).await).await
}

// --- Downloads and history --------------------------------------------------------------------

#[laravel::test]
async fn each_export_downloads_a_dated_xlsx_and_writes_one_entry(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    app.travel_to("2027-03-31T16:30:00Z".parse::<Timestamp>().unwrap());

    // 16:30 UTC is already the next day in Manila: the file is named after the company's date.
    for (path, file) in [
        ("settings/users/export?search=mia", "users-alpha-2027-04-01.xlsx"),
        ("settings/groups/export?app=sales", "groups-alpha-2027-04-01.xlsx"),
        (
            "settings/audit/export?event=group.changed",
            "audit-log-alpha-2027-04-01.xlsx",
        ),
    ] {
        app.get(format!("/alpha/{path}"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_download(file)
            .assert_header_contains("cache-control", "no-store");
    }

    let entries = exported_entries(&s.alpha).await?;
    assert_eq!(entries.len(), 3, "one data.exported entry per export");
    let fields = |log: &AuditLog| -> Vec<(String, Option<String>)> {
        log.changes.0.iter().map(|c| (c.field.clone(), c.new.clone())).collect()
    };
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        fields(&entries[0]),
        [
            ("List".to_owned(), some("Users")),
            ("Filters".to_owned(), some("Search \"mia\"")),
            ("Rows".to_owned(), some("1")),
        ]
    );
    assert_eq!(
        fields(&entries[1]),
        [
            ("List".to_owned(), some("Groups")),
            ("Filters".to_owned(), some("App Sales")),
            ("Rows".to_owned(), some("3")),
        ]
    );
    assert_eq!(entries[2].changes.0[0].new.as_deref(), Some("Audit log"));
    assert_eq!(entries[2].changes.0[1].new.as_deref(), Some("Event group.changed"));
    assert!(
        entries
            .iter()
            .all(|e| e.user_id == Some(admin.id) && e.record_type == "company")
    );
    assert!(exported_entries(&s.beta).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_filters_read_in_words(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    let sales_manager = support::group(&s.alpha, "sales_manager").await?;

    let urls = [
        format!("settings/users/export?search=a&group={}&sort=-name", sales_manager.id),
        "settings/users/export".to_owned(),
        "settings/groups/export?search=man&group_by=app".to_owned(),
        format!(
            "settings/audit/export?user={}&event=updated&record_type=company&from=2027-01-01&to=2027-01-31",
            admin.id
        ),
    ];
    // The user filter is named from the company's own log: the first exports are Ada's entries.
    for url in &urls {
        app.get(format!("/alpha/{url}")).acting_as(&admin).await.assert_ok();
    }

    let described: Vec<String> = exported_entries(&s.alpha)
        .await?
        .iter()
        .map(|e| e.changes.0[1].new.clone().unwrap_or_default())
        .collect();
    assert_eq!(
        described,
        [
            "Search \"a\"; Group Sales: Manager; sorted by Name (Z–A)",
            "No filters",
            "Search \"man\"; grouped by App",
            "User Ada Admin; Event updated; Record type company; From 2027-01-01; To 2027-01-31",
        ]
    );

    Ok(())
}

// --- Same rows as the page --------------------------------------------------------------------

#[laravel::test]
async fn the_users_export_has_the_pages_rows_in_order_across_every_page(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    for n in 0..30 {
        let member =
            create!(User::factory() { name: format!("Member {n:02}"), email: format!("m{n}@alpha.test") }).await?;
        join(&s.alpha, &member).await?;
    }
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager"]).await?;

    let on_pages = page_rows(
        &app,
        &admin,
        "/alpha/settings/users?search=e&sort=-name&per_page=25",
        "users",
        "name",
    )
    .await;
    assert!(on_pages.len() > 25, "spans two pages");

    let sheet = user_exports::sheet(
        &s.alpha,
        &filters(json!({ "search": "e", "sort": "-name", "per_page": 25 })),
    )
    .await?;
    assert_eq!(column(&sheet.rows, 0), on_pages);
    let headers: Vec<&str> = sheet.columns.iter().map(|c| c.header.as_str()).collect();
    assert_eq!(headers, ["Name", "Email", "Groups"]);

    let mia = sheet
        .rows
        .iter()
        .find(|row| text(&row[0]) == "Mia Member")
        .expect("Mia's row");
    assert_eq!(text(&mia[1]), "mia@member.test");
    assert_eq!(text(&mia[2]), "Sales: Manager");

    Ok(())
}

#[laravel::test]
async fn the_groups_export_keeps_the_group_by_order(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;

    let on_pages = page_rows(
        &app,
        &admin,
        "/alpha/settings/groups?group_by=app&per_page=25",
        "groups",
        "name",
    )
    .await;
    let sheet = group_exports::sheet(&s.alpha, &filters(json!({ "group_by": "app" }))).await?;

    assert_eq!(column(&sheet.rows, 1), on_pages);
    let headers: Vec<&str> = sheet.columns.iter().map(|c| c.header.as_str()).collect();
    assert_eq!(headers, ["App", "Name", "Members", "Permissions"]);
    // No header rows: one row per group.
    let groups = Group::query().filter(Group::company_id.eq(s.alpha.id)).count().await?;
    assert_eq!(sheet.rows.len() as u64, groups);

    let administrator = sheet
        .rows
        .iter()
        .find(|row| text(&row[0]) == "Settings" && text(&row[1]) == "Administrator")
        .expect("the Administrator row");
    assert_eq!(administrator[2], Cell::Count(1), "Ada is its only member");
    assert_eq!(administrator[3], Cell::Count(8));

    Ok(())
}

#[laravel::test]
async fn the_audit_export_lists_entries_newest_first_with_changes_and_made_in(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    system_entry(&s.alpha, "First").await?;
    system_entry(&s.alpha, "Second").await?;
    // An edit Beta made to a record Alpha owns lists in Alpha's log, naming Beta.
    audit::change(
        Record::new("product", 1, "Hex bolt", Some(s.beta.id)).owned_by(s.alpha.id),
        "updated",
        "Barcode",
        None,
        Some("123".into()),
    )
    .await?;

    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({ "record_type": "company" })), Visible::ALL).await?;
    assert_eq!(column(&sheet.rows, 4)[..2], ["Second", "First"]);
    assert_eq!(text(&sheet.rows[0][1]), "System");
    assert_eq!(
        text(&sheet.rows[0][2]),
        "Changed",
        "the event's label, as the page shows it"
    );
    assert_eq!(text(&sheet.rows[0][3]), "Company");
    assert_eq!(text(&sheet.rows[0][5]), "Name: Old → New");
    assert_eq!(text(&sheet.rows[0][6]), "", "made in Alpha itself");

    let products = audit_exports::sheet(&s.alpha, &filters(json!({ "record_type": "product" })), Visible::ALL).await?;
    assert_eq!(products.rows.len(), 1);
    assert_eq!(text(&products.rows[0][5]), "Barcode: 123");
    assert_eq!(text(&products.rows[0][6]), "Beta");

    let headers: Vec<&str> = sheet.columns.iter().map(|c| c.header.as_str()).collect();
    assert_eq!(
        headers,
        [
            "When (Asia/Manila)",
            "User",
            "Event",
            "Record type",
            "Record",
            "Changes",
            "Made in"
        ]
    );

    // The page shows the same entries in the same order.
    let page = page_rows(
        &app,
        &admin,
        "/alpha/settings/audit?record_type=company",
        "entries",
        "recordLabel",
    )
    .await;
    assert_eq!(column(&sheet.rows, 4), page);

    Ok(())
}

#[laravel::test]
async fn an_entry_at_1630_utc_reads_as_0030_the_next_day_in_manila(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    assert_eq!(s.alpha.timezone, "Asia/Manila");
    app.travel_to("2027-03-31T16:30:00Z".parse::<Timestamp>().unwrap());
    system_entry(&s.alpha, "Late entry").await?;

    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({ "record_type": "company" })), Visible::ALL).await?;
    let bytes = export::workbook(&sheet, &export::timezone(&s.alpha))?;
    let rows = read_sheet(&bytes);

    assert_eq!(rows[0][0], Data::String("When (Asia/Manila)".to_owned()));
    assert_eq!(rows[1][4], Data::String("Late entry".to_owned()));
    let Data::DateTime(when) = &rows[1][0] else {
        panic!("expected a date, got {:?}", rows[1][0]);
    };
    let (year, month, day, hour, minute, _, _) = when.to_ymd_hms_milli();
    assert_eq!((year, month, day, hour, minute), (2027, 4, 1, 0, 30));
    assert_eq!(cell_format(&bytes, "A2"), "yyyy-mm-dd hh:mm");

    Ok(())
}

// --- Company isolation ------------------------------------------------------------------------

#[laravel::test]
async fn alphas_exports_never_contain_betas_rows(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let _admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    audit::transaction(async || {
        create!(Group {
            company_id: s.beta.id,
            name: "Beta only",
            level: 0
        })
        .await
    })
    .await?;
    system_entry(&s.beta, "Beta secret").await?;

    let users = user_exports::sheet(&s.alpha, &filters(json!({}))).await?;
    assert!(column(&users.rows, 1).contains(&"mia@member.test".to_owned()));
    assert!(!column(&users.rows, 1).contains(&"bea@member.test".to_owned()));

    let groups = group_exports::sheet(&s.alpha, &filters(json!({}))).await?;
    assert!(!column(&groups.rows, 1).contains(&"Beta only".to_owned()));
    assert_eq!(
        groups.rows.len() as u64,
        Group::query().filter(Group::company_id.eq(s.alpha.id)).count().await?
    );

    let audit_rows = audit_exports::sheet(&s.alpha, &filters(json!({})), Visible::ALL).await?;
    assert!(!column(&audit_rows.rows, 4).contains(&"Beta secret".to_owned()));
    assert!(!audit_rows.rows.iter().any(|row| text(&row[4]) == "Beta"));

    Ok(())
}

#[laravel::test]
async fn ids_from_another_company_export_nothing_and_name_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    let beta_group = support::group(&s.beta, "sales_manager").await?;
    put_in_groups(&s.beta, &s.beta_user, &["sales_manager"]).await?;
    audit::act_as(&s.beta_user);
    system_entry(&s.beta, "Beta secret").await?;

    let users = user_exports::sheet(&s.alpha, &filters(json!({ "group": beta_group.id }))).await?;
    assert!(users.rows.is_empty());
    let entries = audit_exports::sheet(&s.alpha, &filters(json!({ "user": s.beta_user.id })), Visible::ALL).await?;
    assert!(entries.rows.is_empty());

    app.get(format!("/alpha/settings/users/export?group={}", beta_group.id))
        .acting_as(&admin)
        .await
        .assert_ok();
    app.get(format!("/alpha/settings/audit/export?user={}", s.beta_user.id))
        .acting_as(&admin)
        .await
        .assert_ok();
    let described: Vec<String> = exported_entries(&s.alpha)
        .await?
        .iter()
        .map(|e| e.changes.0[1].new.clone().unwrap_or_default())
        .collect();
    assert_eq!(
        described,
        [format!("Group #{}", beta_group.id), format!("User #{}", s.beta_user.id)],
        "Beta's group and member names never reach Alpha's log"
    );

    Ok(())
}

#[laravel::test]
async fn a_member_of_one_company_cannot_export_anothers_lists(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;

    for path in EXPORTS {
        assert_cannot_reach(&app, &admin, &format!("/beta/{path}")).await;
    }
    assert!(exported_entries(&s.beta).await?.is_empty());

    Ok(())
}

// --- Permissions ------------------------------------------------------------------------------

#[laravel::test]
async fn each_export_needs_the_lists_view_permission_and_data_export(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let member = &s.alpha_user;

    for (path, view) in [
        ("settings/users/export", Permission::UsersView),
        ("settings/groups/export", Permission::RolesManage),
        ("settings/audit/export", Permission::AuditView),
    ] {
        let url = format!("/alpha/{path}");

        set_overrides(&s.alpha, member, &[(view, true)]).await?;
        app.get(&url).acting_as(member).await.assert_forbidden();

        set_overrides(&s.alpha, member, &[(Permission::DataExport, true)]).await?;
        app.get(&url).acting_as(member).await.assert_forbidden();

        set_overrides(&s.alpha, member, &[(view, true), (Permission::DataExport, true)]).await?;
        app.get(&url).acting_as(member).await.assert_ok();
    }
    assert_eq!(
        exported_entries(&s.alpha).await?.len(),
        3,
        "refused exports log nothing"
    );

    // A denial of data:export wins over the Administrator group.
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    set_overrides(&s.alpha, &admin, &[(Permission::DataExport, false)]).await?;
    for path in EXPORTS {
        app.get(format!("/alpha/{path}"))
            .acting_as(&admin)
            .await
            .assert_forbidden();
    }

    Ok(())
}

#[laravel::test]
async fn a_signed_out_export_request_gets_401_and_is_not_where_login_lands(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &[access::ADMINISTRATOR]).await?;

    let login_page = app.get("/login").await;
    let mut cookies = Vec::new();
    for path in EXPORTS {
        let response = app
            .get(format!("/alpha/{path}"))
            .with_cookies_from(&login_page)
            .header("accept", "application/json")
            .await;
        response.assert_unauthorized();
        cookies.push(response);
    }

    let mut login = app.post("/login").with_cookies_from(&login_page);
    for response in &cookies {
        login = login.with_cookies_from(response);
    }
    login
        .form([("email", "mia@member.test"), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&s.alpha_user);
    assert!(exported_entries(&s.alpha).await?.is_empty());

    Ok(())
}

// --- Limits -----------------------------------------------------------------------------------

/// Adds System entries to the company's log until it holds `total`.
async fn fill_log(company: &Company, total: i64) -> laravel::Result<()> {
    let company_id = company.id;
    let have = AuditLog::query()
        .filter(AuditLog::company_id.eq(company_id) | AuditLog::owner_company_id.eq(company_id))
        .count()
        .await? as i64;
    let missing = total - have;
    db::query!(
        "INSERT INTO audit_logs (company_id, user_name, event, record_type, record_id, record_label, \
         subject_type, subject_id, changes) \
         SELECT {company_id}, 'System', 'updated', 'company', {company_id}, 'Filler ' || n, 'company', \
         {company_id}, '[]'::jsonb FROM generate_series(1, {missing}) AS n"
    )
    .statement()
    .await?;
    Ok(())
}

#[laravel::test]
async fn more_than_10000_audit_entries_are_refused_and_log_nothing(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;

    fill_log(&s.alpha, MAX_ROWS as i64).await?;
    let sheet = audit_exports::sheet(&s.alpha, &filters(json!({})), Visible::ALL).await?;
    assert_eq!(sheet.rows.len(), MAX_ROWS, "exactly 10,000 still exports");

    fill_log(&s.alpha, MAX_ROWS as i64 + 1).await?;
    app.get("/alpha/settings/audit/export")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await
        .assert_invalid_messages(&[("export", "Narrow the filters")]);
    assert!(exported_entries(&s.alpha).await?.is_empty());

    // Narrowed by the filters, the same log exports again.
    app.get("/alpha/settings/audit/export?event=group.changed")
        .acting_as(&admin)
        .await
        .assert_ok();
    assert_eq!(exported_entries(&s.alpha).await?.len(), 1);

    Ok(())
}

// --- The audit page still pages by cursor -----------------------------------------------------

#[laravel::test]
async fn the_audit_page_still_pages_by_cursor_with_its_filters(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    for n in 0..51 {
        system_entry(&s.alpha, &format!("Entry {n}")).await?;
    }

    let first = app
        .get("/alpha/settings/audit?record_type=company&event=updated")
        .acting_as(&admin)
        .await
        .assert_inertia();
    first
        .has_count("entries.data", 50)
        .missing("entries.total")
        .equals("entries.data.0.recordLabel", "Entry 50");
    let next = first
        .prop("entries.next_page_url")
        .and_then(Value::as_str)
        .expect("a next page")
        .to_owned();
    assert!(next.contains("cursor=") && next.contains("event=updated"));
    let next = &next[next.find("/alpha/").unwrap()..];

    app.get(next)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .has_count("entries.data", 1)
        .equals("entries.data.0.recordLabel", "Entry 0")
        .equals("entries.next_page_url", Value::Null);

    Ok(())
}

// --- Average cost in the log ------------------------------------------------------------------

/// Two product settings entries in Alpha: one changed only the average cost, the other the cost and
/// the reorder level.
async fn cost_entries(company: &Company) -> laravel::Result<()> {
    let record = || Record::new("product_settings", 1, "Bolt", Some(company.id)).on("product", 1);
    audit::transaction(async || {
        audit::change(
            record(),
            "updated",
            CompanyProduct::AVERAGE_COST,
            Some("1.0000".into()),
            Some("2.5000".into()),
        )
        .await
    })
    .await?;
    audit::transaction(async || {
        audit::change(
            record(),
            "updated",
            CompanyProduct::AVERAGE_COST,
            Some("2.5000".into()),
            Some("3.7500".into()),
        )
        .await?;
        audit::change(record(), "updated", "Reorder level", None, Some("5.000".into())).await
    })
    .await
}

#[laravel::test]
async fn the_audit_log_and_its_export_hide_the_average_cost_without_products_edit(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    cost_entries(&s.alpha).await?;
    let auditor = &s.alpha_user;
    set_overrides(
        &s.alpha,
        auditor,
        &[(Permission::AuditView, true), (Permission::DataExport, true)],
    )
    .await?;
    let filter = json!({ "record_type": "product_settings" });

    let page = app
        .get("/alpha/settings/audit?record_type=product_settings")
        .acting_as(auditor)
        .await
        .assert_inertia();
    let entries = page.prop("entries.data").cloned().expect("entries");
    assert!(!entries.to_string().contains("Average cost"), "{entries}");
    assert!(!entries.to_string().contains("3.7500"));
    assert_eq!(
        entries.as_array().map(Vec::len),
        Some(1),
        "the cost-only entry is left out, as in the product's History"
    );
    assert_eq!(entries[0]["changes"][0]["field"], "Reorder level");

    let shows_cost = audit_exports::sheet(
        &s.alpha,
        &filters(filter.clone()),
        Visible {
            cost: false,
            ..Visible::ALL
        },
    )
    .await?;
    assert_eq!(column(&shows_cost.rows, 5), ["Reorder level: 5.000"]);
    app.get("/alpha/settings/audit/export?record_type=product_settings")
        .acting_as(auditor)
        .header("accept", "application/json")
        .await
        .assert_ok();
    let rows = exported_entries(&s.alpha).await?;
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0]
            .changes
            .0
            .iter()
            .any(|c| c.field == "Rows" && c.new.as_deref() == Some("1"))
    );

    // With products:edit both entries and both costs show.
    set_overrides(
        &s.alpha,
        auditor,
        &[
            (Permission::AuditView, true),
            (Permission::DataExport, true),
            (Permission::ProductsEdit, true),
        ],
    )
    .await?;
    let entries = app
        .get("/alpha/settings/audit?record_type=product_settings")
        .acting_as(auditor)
        .await
        .assert_inertia()
        .prop("entries.data")
        .cloned()
        .expect("entries");
    assert_eq!(entries.as_array().map(Vec::len), Some(2));
    assert!(entries.to_string().contains("3.7500"));
    let full = audit_exports::sheet(&s.alpha, &filters(filter), Visible::ALL).await?;
    assert_eq!(
        column(&full.rows, 5),
        [
            "Average cost: 2.5000 → 3.7500; Reorder level: 5.000",
            "Average cost: 1.0000 → 2.5000",
        ]
    );

    Ok(())
}

// --- Only from the Export button, and not too often -------------------------------------------

#[laravel::test]
async fn an_export_from_another_site_or_a_plain_link_is_refused_and_logs_nothing(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    put_in_groups(&s.alpha, &admin, &["inventory_manager"]).await?;

    let paths = EXPORTS.iter().copied().chain(["products/export"]);
    for path in paths.clone() {
        // Refused requests count toward the limit of 10 a minute too.
        app.travel(1.minutes());
        let url = format!("/alpha/{path}");
        for (site, accept) in [
            ("cross-site", "text/html"),
            ("cross-site", "application/json"),
            ("same-site", "application/json"),
            // Typed in the address bar or opened from a bookmark.
            ("none", "text/html,application/xhtml+xml"),
            // A same-origin link or navigation, not the button's fetch.
            ("same-origin", "text/html"),
        ] {
            let response = app
                .get(&url)
                .acting_as(&admin)
                .header("sec-fetch-site", site)
                .header("accept", accept)
                .await;
            if site == "same-origin" {
                // Same origin is the app itself, so it may export.
                response.assert_ok();
            } else {
                response.assert_forbidden();
            }
        }
    }
    assert_eq!(
        exported_entries(&s.alpha).await?.len(),
        4,
        "only the same-origin requests exported"
    );

    app.travel(1.minutes());
    for path in paths {
        app.get(format!("/alpha/{path}"))
            .acting_as(&admin)
            .header("accept", "application/json")
            .await
            .assert_ok();
    }

    Ok(())
}

#[laravel::test]
async fn the_eleventh_export_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = admin_of(&s.alpha, "Ada Admin", "ada@admin.test").await?;
    let other = admin_of(&s.alpha, "Otto Admin", "otto@admin.test").await?;
    let export = |user: &User, path: &str| {
        app.get(format!("/alpha/{path}"))
            .acting_as(user)
            .header("accept", "application/json")
    };

    // The four exports share one count per user.
    for n in 0..10 {
        export(&admin, EXPORTS[n % EXPORTS.len()]).await.assert_ok();
    }
    export(&admin, EXPORTS[0]).await.assert_status(429);
    assert_eq!(exported_entries(&s.alpha).await?.len(), 10);

    // Others aren't held up, and the list pages aren't limited.
    export(&other, EXPORTS[2]).await.assert_ok();
    app.get("/alpha/settings/users").acting_as(&admin).await.assert_ok();

    app.travel(1.minutes());
    export(&admin, EXPORTS[1]).await.assert_ok();

    Ok(())
}

// --- Labels -----------------------------------------------------------------------------------

/// The `key: 'Label'` pairs of one `Record<string, string>` object in `lib/history.ts`.
fn ts_labels(source: &str, name: &str) -> BTreeMap<String, String> {
    let start = source
        .find(&format!("export const {name}: Record<string, string> = {{"))
        .unwrap_or_else(|| panic!("no {name} in history.ts"));
    let body = &source[start..];
    let body = &body[body.find('{').expect("an object") + 1..body.find("};").expect("its end")];
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .map(|line| {
            let (key, label) = line
                .trim_end_matches(',')
                .split_once(": ")
                .unwrap_or_else(|| panic!("not a `key: 'Label'` line: {line}"));
            let unquote = |text: &str| text.trim().trim_matches('\'').to_owned();
            (unquote(key), unquote(label))
        })
        .collect()
}

#[test]
fn the_exports_labels_match_the_history_panels() {
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/js/lib/history.ts"))
        .expect("history.ts");

    for (name, keys, label) in [
        ("eventLabels", audit::EVENTS, audit::event_label as fn(&str) -> &str),
        ("recordLabels", audit::RECORD_TYPES, audit::record_type_label),
    ] {
        let ts = ts_labels(&source, name);
        let rust: BTreeMap<String, String> = keys
            .iter()
            .map(|key| ((*key).to_owned(), label(key).to_owned()))
            .collect();
        for (key, text) in &rust {
            assert_ne!(key, text, "{key} has no label in Rust");
        }
        assert_eq!(rust, ts, "{name} in history.ts and the Rust labels differ");
    }
    assert_eq!(
        audit::event_label("something.new"),
        "something.new",
        "unlabelled keys stay as they are"
    );
}

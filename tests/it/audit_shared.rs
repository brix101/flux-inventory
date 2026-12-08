use crate::support;

use crate::support::{entries, gamma, manager_of, page_history, product, save_product, set_price_here, two_companies};
use app::audit::{self, Record};
use app::models::{AuditLog, Category, Company, CompanyProduct, Product, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn owned_by(company: &Company) -> laravel::Result<Product> {
    product(company, "Hex bolt M8", "HB-M8").await
}

async fn rename(app: &Application, user: &User, from: &Company, product: &Product, name: &str) {
    app.put(format!("/{}/products/{}", from.code, product.id))
        .acting_as(user)
        .json(json!({
            "name": name,
            "sku": product.sku,
            "barcode": product.barcode,
            "category_id": product.category_id,
            "product_type": product.product_type,
            "unit_category_id": product.unit_category_id,
            "stock_unit_id": product.stock_unit_id,
            "purchase_unit_id": product.purchase_unit_id,
            "description": product.description,
        }))
        .await
        .assert_redirect();
}

/// The Audit log page's rows and its people filter options, as `user` sees them at `url`.
async fn audit_page(app: &Application, user: &User, url: &str) -> (Vec<Value>, Vec<Value>) {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let list = |path: &str| page.prop(path).and_then(Value::as_array).cloned().expect("a list prop");
    (list("entries.data"), list("users"))
}

/// Only the rows of [`audit_page`].
async fn audit_rows(app: &Application, user: &User, url: &str) -> Vec<Value> {
    audit_page(app, user, url).await.0
}

fn ids(rows: &[Value]) -> Vec<i64> {
    rows.iter().filter_map(|row| row["id"].as_i64()).collect()
}

fn users(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| row["userName"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn renamed(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .filter(|row| row["recordType"] == "product" && row["recordLabel"] == "Hex bolt M8 zinc")
        .collect()
}

/// A system entry logged in `company` for a record `owner` owns.
async fn shared_entry(company: &Company, owner: &Company, label: &str) -> laravel::Result<()> {
    audit::change(
        Record::new("product", 1, label, Some(company.id)).owned_by(owner.id),
        "updated",
        "Name",
        Some("Old".into()),
        Some("New".into()),
    )
    .await
}

#[laravel::test]
async fn the_owners_log_shows_another_companys_edit_naming_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@shared.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@shared.test").await?;
    let bolt = owned_by(&s.beta).await?;

    rename(&app, &ana, &s.alpha, &bolt, "Hex bolt M8 zinc").await;

    let logs = AuditLog::query()
        .filter(AuditLog::record_type.eq("product") & AuditLog::record_id.eq(bolt.id) & AuditLog::event.eq("updated"))
        .get()
        .await?;
    assert_eq!(logs.len(), 1, "one entry, shown in both logs");
    assert_eq!(logs[0].company_id, Some(s.alpha.id));
    assert_eq!(logs[0].owner_company_id, Some(s.beta.id));

    let (beta_rows, beta_people) = audit_page(&app, &ben, "/beta/settings/audit").await;
    let in_beta = renamed(&beta_rows);
    assert_eq!(in_beta.len(), 1, "Beta's log lists Alpha's edit of its product");
    assert_eq!(in_beta[0]["userName"], "Ana Reyes");
    assert_eq!(in_beta[0]["event"], "updated");
    assert_eq!(in_beta[0]["madeIn"], "Alpha", "names the company the edit was made in");
    assert_eq!(in_beta[0]["changes"][0]["new"], "Hex bolt M8 zinc");
    assert!(
        beta_people
            .iter()
            .any(|p| p["label"] == "Ana Reyes" && p["value"].as_str() == Some(ana.id.to_string().as_str())),
        "the person who made it can be picked in Beta's log"
    );

    let (alpha_rows, _) = audit_page(&app, &ana, "/alpha/settings/audit").await;
    let in_alpha = renamed(&alpha_rows);
    assert_eq!(in_alpha.len(), 1, "and in Alpha's own log");
    assert_eq!(in_alpha[0]["id"], in_beta[0]["id"], "the same entry");
    assert!(in_alpha[0]["madeIn"].is_null(), "made here, so no company name");

    Ok(())
}

#[laravel::test]
async fn a_category_rename_stays_in_the_editing_companys_log(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@shared.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@shared.test").await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;

    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&ana)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .assert_redirect();

    let is_rename = |row: &Value| row["recordType"] == "category" && row["recordLabel"] == "Tools";
    let (alpha_rows, _) = audit_page(&app, &ana, "/alpha/settings/audit").await;
    let in_alpha: Vec<_> = alpha_rows.iter().filter(|row| is_rename(row)).collect();
    assert_eq!(in_alpha.len(), 1);
    assert!(in_alpha[0]["madeIn"].is_null());

    let (beta_rows, beta_people) = audit_page(&app, &ben, "/beta/settings/audit").await;
    assert!(!beta_rows.iter().any(is_rename));
    assert!(beta_people.iter().all(|p| p["label"] != "Ana Reyes"));

    Ok(())
}

/// A filter only ever narrows, on both sides of the `company_id OR owner_company_id` match:
/// Alpha's own entries never reach Beta's log, and Beta's own entries by Ben never show under
/// Ana's name, nor hers under his.
#[laravel::test]
async fn filters_work_on_entries_from_both_sides(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@shared.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@shared.test").await?;
    let bolt = owned_by(&s.beta).await?;
    let hardware = create!(Category::factory() { name: "Hardware" }).await?;
    let paint = create!(Category::factory() { name: "Paint" }).await?;

    app.travel_to("2026-06-01T02:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    // Beta's own entries, by Ben.
    app.put(format!("/beta/categories/{}", paint.id))
        .acting_as(&ben)
        .json(json!({ "name": "Coatings", "parent_id": null }))
        .await
        .assert_redirect();
    let bolt = save_product(&app, &ben, "beta", &bolt, json!({ "description": "By Ben" })).await?;
    rename(&app, &ana, &s.alpha, &bolt, "Hex bolt M8 zinc").await;
    // Ana's own Alpha entry: it must never leak into Beta's log through a filter.
    app.put(format!("/alpha/categories/{}", hardware.id))
        .acting_as(&ana)
        .json(json!({ "name": "Tools", "parent_id": null }))
        .await
        .assert_redirect();
    app.travel_to("2026-06-05T02:00:00Z".parse::<laravel::time::Timestamp>().unwrap());

    let alpha_only = |rows: &[Value]| {
        rows.iter()
            .any(|row| row["recordType"] == "category" && row["recordLabel"] == "Tools")
    };
    let beta = |query: &str| format!("/beta/settings/audit?{query}");
    let matching = [
        beta(&format!("user={}", ana.id)),
        beta("event=updated"),
        beta("record_type=product"),
        beta(&format!("user={}&event=updated&record_type=product", ana.id)),
        beta("from=2026-06-01&to=2026-06-01"),
        beta(&format!("user={}&from=2026-06-01&to=2026-06-02", ana.id)),
    ];
    for url in &matching {
        let rows = audit_rows(&app, &ben, url).await;
        assert_eq!(renamed(&rows).len(), 1, "{url} lists the edit");
        assert!(!alpha_only(&rows), "{url} shows no Alpha-only entry");
    }

    let missing = [
        beta(&format!("user={}", ben.id)),
        beta("event=created&record_type=product"),
        beta("record_type=category"),
        beta(&format!("user={}&record_type=category", ana.id)),
        beta("from=2026-06-02"),
        beta("to=2026-05-31"),
    ];
    for url in &missing {
        let rows = audit_rows(&app, &ben, url).await;
        assert!(renamed(&rows).is_empty(), "{url} hides the edit");
        assert!(!alpha_only(&rows), "{url}");
    }

    // Each person filter gets only that person's entries, from either side.
    let rows = audit_rows(&app, &ben, &beta(&format!("user={}", ana.id))).await;
    assert_eq!(users(&rows), ["Ana Reyes"]);
    assert_eq!(rows[0]["madeIn"], "Alpha");
    let rows = audit_rows(&app, &ben, &beta(&format!("user={}&record_type=product", ben.id))).await;
    assert_eq!(users(&rows), ["Ben Cruz"]);
    assert!(rows[0]["madeIn"].is_null());
    let rows = audit_rows(&app, &ben, &beta("record_type=category")).await;
    assert_eq!(users(&rows), ["Ben Cruz"]);

    // Alpha's log has Ana's two edits, neither marked as made elsewhere, and none of Ben's.
    let rows = audit_rows(&app, &ana, &format!("/alpha/settings/audit?user={}", ana.id)).await;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row["madeIn"].is_null()));
    let rows = audit_rows(&app, &ana, "/alpha/settings/audit?record_type=product").await;
    assert_eq!(users(&rows), ["Ana Reyes"]);
    let rows = audit_rows(&app, &ana, "/alpha/settings/audit?record_type=category").await;
    assert_eq!(users(&rows), ["Ana Reyes"]);
    assert!(alpha_only(&rows));

    Ok(())
}

/// A company that neither made nor owns an entry never sees it, whatever filter it points at the
/// others' people, record types and events, and can't open their logs.
#[laravel::test]
async fn a_company_never_sees_entries_it_neither_made_nor_owns(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@shared.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@shared.test").await?;
    let gus = manager_of(&gamma, "Gus Gamma", "gus@shared.test").await?;

    // Alpha edits products owned by Alpha and by Gamma; Gamma edits one Alpha owns.
    shared_entry(&s.alpha, &s.alpha, "Alpha-owned, edited in Alpha").await?;
    shared_entry(&s.alpha, &gamma, "Gamma-owned, edited in Alpha").await?;
    shared_entry(&gamma, &s.alpha, "Alpha-owned, edited in Gamma").await?;
    // Real work on an Alpha-owned product: a rename and shared price from Alpha, a price here in
    // each of Alpha and Gamma, and an archive from Alpha.
    let alpha_owned = owned_by(&s.alpha).await?;
    let alpha_owned = save_product(
        &app,
        &ana,
        "alpha",
        &alpha_owned,
        json!({ "name": "Hex bolt M8 zinc", "sale_price": "3" }),
    )
    .await?;
    set_price_here(&app, &ana, "alpha", &alpha_owned, json!("4")).await;
    set_price_here(&app, &gus, "gamma", &alpha_owned, json!("5")).await;
    app.post(format!("/alpha/products/{}/archive", alpha_owned.id))
        .acting_as(&ana)
        .json(json!({}))
        .await
        .assert_redirect();

    let labels = |rows: &[Value]| -> Vec<String> {
        rows.iter()
            .filter(|row| row["recordType"] == "product" && row["event"] == "updated")
            .map(|row| row["recordLabel"].as_str().unwrap().to_owned())
            .collect()
    };

    let (rows, people) = audit_page(&app, &ben, "/beta/settings/audit").await;
    assert!(labels(&rows).is_empty(), "Beta neither made nor owns any of them");
    assert!(
        people
            .iter()
            .all(|p| p["label"] != "Ana Reyes" && p["label"] != "Gus Gamma")
    );
    let beta = |query: String| format!("/beta/settings/audit?{query}");
    let tampered = [
        beta(String::new()),
        beta(format!("user={}", ana.id)),
        beta(format!("user={}", gus.id)),
        beta("record_type=product".to_owned()),
        beta("record_type=product_settings".to_owned()),
        beta("event=product.archived".to_owned()),
        beta(format!("owner_company_id={}", s.alpha.id)),
        beta(format!("company_id={}", s.alpha.id)),
    ];
    for url in &tampered {
        let rows = audit_rows(&app, &ben, url).await;
        assert!(
            rows.iter()
                .all(|row| row["recordType"] != "product" && row["recordType"] != "product_settings"),
            "{url}: {rows:?}"
        );
        assert!(rows.iter().all(|row| row["madeIn"].is_null()), "{url}");
    }

    let rows = audit_rows(&app, &gus, "/gamma/settings/audit?record_type=product").await;
    let mut seen = labels(&rows);
    seen.sort();
    assert_eq!(seen, ["Alpha-owned, edited in Gamma", "Gamma-owned, edited in Alpha"]);
    let made_in_alpha = rows
        .iter()
        .find(|row| row["recordLabel"] == "Gamma-owned, edited in Alpha")
        .unwrap();
    assert_eq!(made_in_alpha["madeIn"], "Alpha");
    // Gamma's own price here stays in Gamma; Alpha's never reaches it.
    let rows = audit_rows(&app, &gus, "/gamma/settings/audit?record_type=product_settings").await;
    assert_eq!(users(&rows), ["Gus Gamma"]);

    let rows = audit_rows(&app, &ana, "/alpha/settings/audit?record_type=product").await;
    let mut seen = labels(&rows);
    seen.sort();
    assert_eq!(
        seen,
        [
            "Alpha-owned, edited in Alpha",
            "Alpha-owned, edited in Gamma",
            "Gamma-owned, edited in Alpha",
            "Hex bolt M8 zinc",
        ]
    );
    let made_in_gamma = rows
        .iter()
        .find(|row| row["recordLabel"] == "Alpha-owned, edited in Gamma")
        .unwrap();
    assert_eq!(made_in_gamma["madeIn"], "Gamma");
    let rows = audit_rows(&app, &ana, "/alpha/settings/audit?record_type=product_settings").await;
    assert_eq!(
        users(&rows),
        ["Ana Reyes"],
        "Gamma's price here isn't in the owner's log"
    );

    for (user, url) in [
        (&ben, "/alpha/settings/audit"),
        (&ben, "/gamma/settings/audit"),
        (&gus, "/alpha/settings/audit"),
        (&gus, "/beta/settings/audit"),
    ] {
        support::assert_cannot_reach(&app, user, url).await;
    }

    Ok(())
}

/// Decided: an owner change shows in the new owner's log (and the editing company's), not the
/// old owner's.
#[laravel::test]
async fn an_owner_change_shows_in_the_new_owners_log_and_the_editing_companys(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@super.test", is_super_admin: true }).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    save_product(&app, &admin, "gamma", &bolt, json!({ "owner_company_id": s.beta.id })).await?;

    let logs = entries("product", bolt.id).await?;
    let moved = logs.last().expect("the owner change is logged");
    assert_eq!(moved.company_id, Some(gamma.id));
    assert_eq!(moved.owner_company_id, Some(s.beta.id));
    assert_eq!(moved.changes.0.len(), 1);
    assert_eq!(moved.changes.0[0].field, "Owner");
    assert_eq!(moved.changes.0[0].old.as_deref(), Some("Alpha"));
    assert_eq!(moved.changes.0[0].new.as_deref(), Some("Beta"));

    let in_beta = audit_rows(&app, &ben, "/beta/settings/audit?record_type=product").await;
    let row = in_beta.iter().find(|row| row["id"] == moved.id).expect("in Beta's log");
    assert_eq!(row["madeIn"], "Gamma");
    assert_eq!(row["userName"], "Sam Super");

    let in_gamma = audit_rows(&app, &admin, "/gamma/settings/audit?record_type=product").await;
    let row = in_gamma
        .iter()
        .find(|row| row["id"] == moved.id)
        .expect("in Gamma's log");
    assert!(row["madeIn"].is_null());

    let in_alpha = audit_rows(&app, &ana, "/alpha/settings/audit?record_type=product").await;
    assert!(!ids(&in_alpha).contains(&moved.id), "not in the old owner's log");

    // Every company's product page shows it.
    for (code, user) in [("alpha", &ana), ("beta", &ben)] {
        let history = page_history(&app, user, format!("/{code}/products/{}", bolt.id)).await;
        assert!(
            ids(&history).contains(&moved.id),
            "{code}'s page shows the owner change"
        );
    }

    Ok(())
}

/// Product settings set no owner: Alpha's price here and Hide here on a Beta-owned product stay
/// in Alpha's log and on Alpha's page, whatever filter Beta uses.
#[laravel::test]
async fn settings_on_another_companys_product_stay_in_the_editing_company(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;

    set_price_here(&app, &ana, "alpha", &bolt, json!("13")).await;
    app.post(format!("/alpha/products/{}/company-archive", bolt.id))
        .acting_as(&ana)
        .json(json!({}))
        .await
        .assert_redirect();
    let row = CompanyProduct::for_company(s.alpha.id, bolt.id)
        .await?
        .expect("Alpha's row");
    let alpha_entries = entries("product_settings", row.id).await?;
    assert_eq!(alpha_entries.len(), 2);
    assert!(alpha_entries.iter().all(|e| e.owner_company_id.is_none()));
    let alpha_ids = ids(&alpha_entries.iter().map(|e| json!({ "id": e.id })).collect::<Vec<_>>());

    for query in [
        String::new(),
        "record_type=product_settings".to_owned(),
        format!("user={}", ana.id),
        "event=product.hidden".to_owned(),
        "event=updated&record_type=product_settings".to_owned(),
    ] {
        let rows = audit_rows(&app, &ben, &format!("/beta/settings/audit?{query}")).await;
        assert!(
            ids(&rows).iter().all(|id| !alpha_ids.contains(id)),
            "Beta's log with ?{query} shows Alpha's settings"
        );
    }
    let beta_page = page_history(&app, &ben, format!("/beta/products/{}", bolt.id)).await;
    assert!(ids(&beta_page).iter().all(|id| !alpha_ids.contains(id)));

    let in_alpha = audit_rows(&app, &ana, "/alpha/settings/audit?record_type=product_settings").await;
    assert_eq!(ids(&in_alpha).len(), 2);
    assert!(in_alpha.iter().all(|row| row["madeIn"].is_null()));
    let alpha_page = page_history(&app, &ana, format!("/alpha/products/{}", bolt.id)).await;
    assert!(alpha_ids.iter().all(|id| ids(&alpha_page).contains(id)));

    Ok(())
}

#[laravel::test]
async fn archiving_another_companys_product_shows_in_its_log_naming_the_editor(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@review.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@review.test").await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;

    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&ana)
        .json(json!({}))
        .await
        .assert_redirect();
    app.delete(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&ana)
        .await
        .assert_redirect();

    for event in ["product.archived", "product.restored"] {
        let rows = audit_rows(&app, &ben, &format!("/beta/settings/audit?event={event}")).await;
        assert_eq!(rows.len(), 1, "{event} in Beta's log");
        assert_eq!(rows[0]["madeIn"], "Alpha");
        assert_eq!(rows[0]["userName"], "Ana Reyes");
        let rows = audit_rows(&app, &ana, &format!("/alpha/settings/audit?event={event}")).await;
        assert_eq!(rows.len(), 1, "{event} in Alpha's log");
        assert!(rows[0]["madeIn"].is_null());
    }

    Ok(())
}

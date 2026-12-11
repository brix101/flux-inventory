//! Sprint 14 slice 3, edges: supplier prices across companies, per-action permissions, crafted
//! bodies, history, the unique race, Remove, used-by and the Purchased button's limits.

use std::collections::BTreeMap;

use crate::support::{
    TwoCompanies, customer, customer_and_supplier, edit_form, entries, gamma, join, manager_of, member_in,
    page_history, po_line, product, purchase_order, set_po_state, supplier, supplier_price, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::models::{
    AuditLog, Company, PoState, Product, PurchaseOrder, PurchaseOrderLine, SupplierPrice, Unit, UnitCategory, User,
};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

struct Setup {
    s: TwoCompanies,
    acme: app::models::Partner,
    bolt: Product,
    alpha_buyer: User,
    beta_buyer: User,
}

async fn setup() -> laravel::Result<Setup> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let alpha_buyer = member_in(&s.alpha, "Ada Buyer", "ada@edges.test", &["purchase_user"]).await?;
    let beta_buyer = member_in(&s.beta, "Bo Buyer", "bo@edges.test", &["purchase_user"]).await?;
    Ok(Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        beta_buyer,
    })
}

fn url(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}/supplier-prices", product.id)
}

fn price_url(code: &str, price: &SupplierPrice) -> String {
    format!("/{code}/products/{}/supplier-prices/{}", price.product_id, price.id)
}

fn form(supplier_id: i64, price: &str, currency: &str) -> Value {
    json!({
        "supplier_id": supplier_id,
        "supplier_code": null,
        "unit_id": null,
        "price": price,
        "currency": currency,
        "min_quantity": null,
        "lead_time_days": null,
    })
}

fn with(mut form: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

async fn prices_of(product: &Product) -> laravel::Result<Vec<SupplierPrice>> {
    SupplierPrice::query()
        .filter(SupplierPrice::product_id.eq(product.id))
        .order_by(SupplierPrice::id)
        .get()
        .await
}

async fn supplier_price_entries() -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq(SupplierPrice::RECORD_TYPE))
        .order_by(AuditLog::id)
        .get()
        .await
}

/// A member of `company` in these groups, with these overrides on top.
async fn member_with(
    company: &Company,
    email: &str,
    groups: &[&str],
    overrides: &[(Permission, bool)],
) -> laravel::Result<User> {
    let user = member_in(company, "Edge Tester", email, groups).await?;
    let overrides: BTreeMap<Permission, bool> = overrides.iter().copied().collect();
    audit::transaction(async || access::set_overrides(company, &user, &overrides).await).await?;
    Ok(user)
}

/// The supplier price entries `user` sees in the company's Audit log.
async fn audit_log_rows(app: &Application, user: &User, code: &str) -> Vec<Value> {
    let response = app.get(format!("/{code}/settings/audit")).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .expect("rows")
        .iter()
        .filter(|row| row["recordType"] == "supplier_price")
        .cloned()
        .collect()
}

async fn tab_rows(app: &Application, user: &User, code: &str, product: &Product) -> Option<Vec<Value>> {
    let response = app
        .get(format!("/{code}/products/{}", product.id))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("supplierPrices")
        .map(|rows| rows.as_array().cloned().expect("a list"))
}

// ---------------------------------------------------------------------------------------------
// Isolation and the shared record
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_price_added_in_beta_and_removed_from_gamma_logs_in_the_acting_and_owning_companies(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        beta_buyer,
        ..
    } = setup().await?;
    let gamma = gamma().await?;
    let gamma_buyer = member_in(&gamma, "Gil Buyer", "gil@edges.test", &["purchase_user"]).await?;

    app.post(url("beta", &bolt))
        .acting_as(&beta_buyer)
        .json(form(acme.id, "10", "PHP"))
        .await
        .assert_redirect();
    let price = prices_of(&bolt).await?.remove(0);
    assert_eq!(
        price.owner_company_id, s.beta.id,
        "owned by the company it was added in"
    );

    let logged = entries(SupplierPrice::RECORD_TYPE, price.id).await?;
    assert_eq!(logged.len(), 1, "one entry for the create");
    assert_eq!(logged[0].event, "created");
    assert_eq!(logged[0].company_id, Some(s.beta.id));
    assert_eq!(logged[0].owner_company_id, Some(s.beta.id));

    app.delete(price_url("gamma", &price))
        .acting_as(&gamma_buyer)
        .json(json!({}))
        .await
        .assert_redirect();
    let logged = entries(SupplierPrice::RECORD_TYPE, price.id).await?;
    assert_eq!(logged.len(), 2);
    assert_eq!(logged[1].event, "deleted");
    assert_eq!(logged[1].company_id, Some(gamma.id));
    assert_eq!(logged[1].owner_company_id, Some(s.beta.id));

    // Alpha neither made nor owns either: its log stays empty of them, though its product page
    // shows both (a shared record).
    let alpha_reader = member_in(
        &s.alpha,
        "Ann Reader",
        "ann@edges.test",
        &["purchase_user", access::ADMINISTRATOR],
    )
    .await?;
    assert!(audit_log_rows(&app, &alpha_reader, "alpha").await.is_empty());
    let history = page_history(&app, &alpha_reader, format!("/alpha/products/{}", bolt.id)).await;
    let shown = history
        .iter()
        .filter(|entry| entry["recordType"] == "supplier_price")
        .count();
    assert_eq!(shown, 2, "{history:?}");

    let beta_reader = member_in(
        &s.beta,
        "Ben Reader",
        "ben@edges.test",
        &["purchase_user", access::ADMINISTRATOR],
    )
    .await?;
    assert_eq!(
        audit_log_rows(&app, &beta_reader, "beta").await.len(),
        2,
        "made and owned"
    );
    Ok(())
}

#[laravel::test]
async fn unknown_or_mismatched_ids_are_404_and_change_nothing(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let before = supplier_price_entries().await?.len();

    for target in [
        format!("/alpha/products/{}/supplier-prices/{}", nut.id, price.id),
        format!("/alpha/products/{}/supplier-prices/999999", bolt.id),
        format!("/alpha/products/999999/supplier-prices/{}", price.id),
    ] {
        app.put(&target)
            .acting_as(&alpha_buyer)
            .json(form(acme.id, "1", "USD"))
            .await
            .assert_not_found();
        app.delete(&target)
            .acting_as(&alpha_buyer)
            .json(json!({}))
            .await
            .assert_not_found();
    }
    app.post("/alpha/products/999999/supplier-prices")
        .acting_as(&alpha_buyer)
        .json(form(acme.id, "1", "USD"))
        .await
        .assert_not_found();

    let kept = SupplierPrice::find_or_fail(price.id).await?;
    assert_eq!(
        (kept.price.to_string(), kept.currency),
        ("12.5000".to_owned(), "PHP".to_owned())
    );
    assert!(prices_of(&nut).await?.is_empty());
    assert_eq!(supplier_price_entries().await?.len(), before);
    Ok(())
}

#[laravel::test]
async fn guests_and_people_outside_the_company_are_refused(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    // Holds suppliers:edit, but only in Beta.
    let outsider = member_in(&s.beta, "Oli Outsider", "oli@edges.test", &["purchase_manager"]).await?;

    let refused = |status: u16| status == 401 || status == 403 || status == 404;
    for (method, target) in [
        ("post", url("alpha", &bolt)),
        ("put", price_url("alpha", &price)),
        ("delete", price_url("alpha", &price)),
    ] {
        let request = |user: Option<&User>| {
            let request = match method {
                "post" => app.post(&target),
                "put" => app.put(&target),
                _ => app.delete(&target),
            };
            let request = request.json(form(acme.id, "99", "USD"));
            match user {
                Some(user) => request.acting_as(user),
                None => request,
            }
        };
        let status = request(None).await.status().as_u16();
        assert!(refused(status), "guest {method} {target}: {status}");
        let status = request(Some(&outsider)).await.status().as_u16();
        assert!(refused(status), "outsider {method} {target}: {status}");
    }

    let kept = prices_of(&bolt).await?;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].price.to_string(), "12.5000");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Permissions, one user per case
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn suppliers_edit_allows_each_action(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    // `suppliers:edit` alone on top of a viewer (no other Purchase permission).
    let editor = member_with(
        &s.alpha,
        "edit@edges.test",
        &["viewer"],
        &[(Permission::SuppliersEdit, true)],
    )
    .await?;

    app.post(url("alpha", &bolt))
        .acting_as(&editor)
        .json(form(acme.id, "5", "PHP"))
        .await
        .assert_redirect();
    let price = prices_of(&bolt).await?.remove(0);
    app.put(price_url("alpha", &price))
        .acting_as(&editor)
        .json(form(acme.id, "6", "PHP"))
        .await
        .assert_redirect();
    assert_eq!(SupplierPrice::find_or_fail(price.id).await?.price.to_string(), "6.0000");
    app.delete(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(prices_of(&bolt).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn an_override_taking_suppliers_edit_away_refuses_each_action(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let blocked = member_with(
        &s.alpha,
        "blocked@edges.test",
        &["purchase_manager"],
        &[(Permission::SuppliersEdit, false)],
    )
    .await?;

    app.post(url("alpha", &bolt))
        .acting_as(&blocked)
        .json(form(acme.id, "1", "USD"))
        .await
        .assert_forbidden();
    app.put(price_url("alpha", &price))
        .acting_as(&blocked)
        .json(form(acme.id, "2", "PHP"))
        .await
        .assert_forbidden();
    app.delete(price_url("alpha", &price))
        .acting_as(&blocked)
        .json(json!({}))
        .await
        .assert_forbidden();

    // The tab still shows (suppliers:view stays).
    let rows = tab_rows(&app, &blocked, "alpha", &bolt).await.expect("suppliers:view");
    assert_eq!(rows.len(), 1);
    assert_eq!(prices_of(&bolt).await?[0].price.to_string(), "12.5000");
    Ok(())
}

/// The toast names the product, so saving a price also needs to see products.
#[laravel::test]
async fn an_override_taking_products_view_away_refuses_each_action(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let blind = member_with(
        &s.alpha,
        "blind@edges.test",
        &["purchase_manager"],
        &[(Permission::ProductsView, false)],
    )
    .await?;

    app.post(url("alpha", &bolt))
        .acting_as(&blind)
        .json(form(acme.id, "1", "USD"))
        .await
        .assert_forbidden();
    app.put(price_url("alpha", &price))
        .acting_as(&blind)
        .json(form(acme.id, "2", "PHP"))
        .await
        .assert_forbidden();
    app.delete(price_url("alpha", &price))
        .acting_as(&blind)
        .json(json!({}))
        .await
        .assert_forbidden();
    assert_eq!(prices_of(&bolt).await?.len(), 1);
    assert_eq!(prices_of(&bolt).await?[0].price.to_string(), "12.5000");
    Ok(())
}

#[laravel::test]
async fn a_super_admin_may_add_edit_and_remove(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@edges.test", is_super_admin: true }).await?;
    join(&s.alpha, &admin).await?;

    app.post(url("alpha", &bolt))
        .acting_as(&admin)
        .json(with(
            form(acme.id, "5", "PHP"),
            json!({ "owner_company_id": s.beta.id }),
        ))
        .await
        .assert_redirect();
    let price = prices_of(&bolt).await?.remove(0);
    assert_eq!(
        price.owner_company_id, s.alpha.id,
        "a new price is owned where it was added"
    );
    app.put(price_url("alpha", &price))
        .acting_as(&admin)
        .json(form(acme.id, "6", "PHP"))
        .await
        .assert_redirect();
    app.delete(price_url("alpha", &price))
        .acting_as(&admin)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(prices_of(&bolt).await?.is_empty());
    Ok(())
}

/// The permission check runs only after `Valid<T>`: someone without `suppliers:edit` sending a
/// bad body learns the validation rules (422) instead of getting a 403.
#[laravel::test]
async fn a_bad_body_without_suppliers_edit_is_still_403(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let viewer = member_in(&s.alpha, "Val Viewer", "val@edges.test", &["viewer"]).await?;
    let bad = json!({ "supplier_id": "x", "price": "-1", "currency": 5 });

    let created = app.post(url("alpha", &bolt)).acting_as(&viewer).json(bad.clone()).await;
    let updated = app.put(price_url("alpha", &price)).acting_as(&viewer).json(bad).await;
    assert_eq!(
        (created.status().as_u16(), updated.status().as_u16()),
        (403, 403),
        "refused for permission before validation"
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The owner
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn an_owner_sent_by_anyone_else_is_never_read(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        beta_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;

    for owner in [json!(s.beta.id), json!("abc"), json!(-1), json!(999_999), json!([1])] {
        app.put(price_url("beta", &price))
            .acting_as(&beta_buyer)
            .json(with(form(acme.id, "12.5", "PHP"), json!({ "owner_company_id": owner })))
            .await
            .assert_redirect();
    }
    assert_eq!(
        SupplierPrice::find_or_fail(price.id).await?.owner_company_id,
        s.alpha.id
    );
    let changed: Vec<AuditLog> = entries(SupplierPrice::RECORD_TYPE, price.id)
        .await?
        .into_iter()
        .filter(|entry| entry.event == "updated")
        .collect();
    assert!(changed.is_empty(), "nothing changed, nothing logged");
    Ok(())
}

#[laravel::test]
async fn a_super_admin_may_only_pick_an_active_company(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let admin = create!(User::factory() { name: "Sam Super", email: "sam@edges.test", is_super_admin: true }).await?;
    join(&s.alpha, &admin).await?;
    let mut closed = gamma().await?;
    audit::transaction(async || {
        update!(closed { is_active: false }).await?;
        Ok(())
    })
    .await?;

    for owner in [json!(closed.id), json!(999_999)] {
        app.put(price_url("alpha", &price))
            .acting_as(&admin)
            .json(with(form(acme.id, "13", "PHP"), json!({ "owner_company_id": owner })))
            .await
            .assert_invalid(&["owner_company_id"]);
    }
    let status = app
        .put(price_url("alpha", &price))
        .acting_as(&admin)
        .json(with(form(acme.id, "13", "PHP"), json!({ "owner_company_id": "abc" })))
        .await
        .status()
        .as_u16();
    assert_eq!(status, 422, "a wrong type is a validation error");
    let kept = SupplierPrice::find_or_fail(price.id).await?;
    assert_eq!(
        (kept.owner_company_id, kept.price.to_string()),
        (s.alpha.id, "12.5000".to_owned())
    );

    // Empty keeps the owner; Beta moves it, logged as an Owner change.
    app.put(price_url("alpha", &price))
        .acting_as(&admin)
        .json(with(form(acme.id, "12.5", "PHP"), json!({ "owner_company_id": null })))
        .await
        .assert_redirect();
    assert_eq!(
        SupplierPrice::find_or_fail(price.id).await?.owner_company_id,
        s.alpha.id
    );
    app.put(price_url("alpha", &price))
        .acting_as(&admin)
        .json(with(
            form(acme.id, "12.5", "PHP"),
            json!({ "owner_company_id": s.beta.id }),
        ))
        .await
        .assert_redirect();
    let entry = entries(SupplierPrice::RECORD_TYPE, price.id).await?.pop().unwrap();
    assert_eq!(entry.event, "updated");
    let changes = format!("{:?}", entry.changes);
    assert!(changes.contains("wner"), "{changes}");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Crafted bodies
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn crafted_bodies_are_422_never_500(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let kilogram = Unit::find_or_fail(Unit::KG).await?;
    let buyer_only = customer(&s.alpha, "Carla Customer").await?;
    let mut archived = supplier(&s.alpha, "Old Supply").await?;
    audit::transaction(async || update!(archived { active: false }).await).await?;

    let base = form(acme.id, "12.5", "PHP");
    let cases: Vec<(Value, &str)> = vec![
        (with(base.clone(), json!({ "supplier_id": "abc" })), "supplier_id"),
        (with(base.clone(), json!({ "supplier_id": 1.5 })), "supplier_id"),
        (with(base.clone(), json!({ "supplier_id": null })), "supplier_id"),
        (with(base.clone(), json!({ "supplier_id": -1 })), "supplier_id"),
        (
            with(base.clone(), json!({ "supplier_id": buyer_only.id })),
            "supplier_id",
        ),
        (with(base.clone(), json!({ "supplier_id": archived.id })), "supplier_id"),
        (with(base.clone(), json!({ "supplier_id": i64::MAX })), "supplier_id"),
        (with(base.clone(), json!({ "price": "abc" })), "price"),
        (with(base.clone(), json!({ "price": "" })), "price"),
        (with(base.clone(), json!({ "price": "1.00001" })), "price"),
        (
            with(base.clone(), json!({ "price": "99999999999999999999999999" })),
            "price",
        ),
        (with(base.clone(), json!({ "price": "1e30" })), "price"),
        (with(base.clone(), json!({ "price": "NaN" })), "price"),
        (with(base.clone(), json!({ "price": [1] })), "price"),
        (with(base.clone(), json!({ "price": "-0.0001" })), "price"),
        (with(base.clone(), json!({ "currency": "usdd" })), "currency"),
        (with(base.clone(), json!({ "currency": "" })), "currency"),
        (with(base.clone(), json!({ "currency": 123 })), "currency"),
        (with(base.clone(), json!({ "currency": "ÜSD" })), "currency"),
        (with(base.clone(), json!({ "unit_id": kilogram.id })), "unit_id"),
        (with(base.clone(), json!({ "unit_id": "pcs" })), "unit_id"),
        (with(base.clone(), json!({ "unit_id": -5 })), "unit_id"),
        (with(base.clone(), json!({ "min_quantity": "-1" })), "min_quantity"),
        (with(base.clone(), json!({ "min_quantity": "abc" })), "min_quantity"),
        (
            with(base.clone(), json!({ "min_quantity": "100000000000" })),
            "min_quantity",
        ),
        (
            with(base.clone(), json!({ "lead_time_days": "soon" })),
            "lead_time_days",
        ),
        (with(base.clone(), json!({ "lead_time_days": 1.5 })), "lead_time_days"),
        (
            with(base.clone(), json!({ "lead_time_days": 99_999_999_999_i64 })),
            "lead_time_days",
        ),
        (with(base.clone(), json!({ "supplier_code": 12 })), "supplier_code"),
        (with(base.clone(), json!({ "supplier_code": ["a"] })), "supplier_code"),
    ];
    for (body, field) in &cases {
        let response = app
            .post(url("alpha", &bolt))
            .acting_as(&alpha_buyer)
            .json(body.clone())
            .await;
        let status = response.status().as_u16();
        assert_eq!(status, 422, "{field} with {body}: {status} {}", response.text());
        let errors = response.json();
        assert!(errors["errors"].get(*field).is_some(), "{field} with {body}: {errors}");
    }
    assert!(prices_of(&bolt).await?.is_empty());
    assert!(
        supplier_price_entries().await?.is_empty(),
        "a refused save logs nothing"
    );

    // The same on edit, and the row stays as it was.
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let before = entries(SupplierPrice::RECORD_TYPE, price.id).await?.len();
    for (body, field) in &cases {
        let response = app
            .put(price_url("alpha", &price))
            .acting_as(&alpha_buyer)
            .json(body.clone())
            .await;
        let status = response.status().as_u16();
        // Keeping an archived supplier is fine on edit only when it's the price's own supplier.
        assert_eq!(status, 422, "edit {field} with {body}: {status}");
    }
    let kept = SupplierPrice::find_or_fail(price.id).await?;
    assert_eq!(
        (kept.price.to_string(), kept.currency.as_str()),
        ("12.5000".to_owned(), "PHP")
    );
    assert_eq!(entries(SupplierPrice::RECORD_TYPE, price.id).await?.len(), before);

    // An empty body and a non-object.
    for body in [json!({}), json!([]), json!("x"), json!(null)] {
        let status = app
            .post(url("alpha", &bolt))
            .acting_as(&alpha_buyer)
            .json(body.clone())
            .await
            .status()
            .as_u16();
        assert!(status == 422 || status == 400, "{body}: {status}");
    }
    Ok(())
}

#[laravel::test]
async fn the_largest_allowed_values_and_both_roles_save(app: Application) -> laravel::Result<()> {
    let Setup {
        s, bolt, alpha_buyer, ..
    } = setup().await?;
    let both = customer_and_supplier(&s.alpha, "Both Ways").await?;

    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(with(
            form(both.id, "9999999999", " usd "),
            json!({ "min_quantity": "99999999999", "lead_time_days": 0, "supplier_code": "" }),
        ))
        .await
        .assert_redirect();
    let saved = prices_of(&bolt).await?.remove(0);
    assert_eq!(saved.price.to_string(), "9999999999.0000");
    assert_eq!(saved.currency, "USD", "trimmed and uppercased");
    assert_eq!(
        saved.min_quantity.map(|q| q.to_string()),
        Some("99999999999.000".to_owned())
    );
    assert_eq!(saved.lead_time_days, Some(0));
    assert_eq!(saved.supplier_code, None, "an empty code is stored as empty, not \"\"");
    Ok(())
}

#[laravel::test]
async fn switching_to_an_archived_or_non_supplier_contact_on_edit_is_refused(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let mut archived = supplier(&s.alpha, "Old Supply").await?;
    audit::transaction(async || update!(archived { active: false }).await).await?;
    let buyer_only = customer(&s.alpha, "Carla Customer").await?;
    let other = supplier(&s.beta, "Zeta Parts").await?;

    for partner in [archived.id, buyer_only.id, 999_999] {
        app.put(price_url("alpha", &price))
            .acting_as(&alpha_buyer)
            .json(form(partner, "12.5", "PHP"))
            .await
            .assert_invalid(&["supplier_id"]);
    }
    assert_eq!(SupplierPrice::find_or_fail(price.id).await?.supplier_id, acme.id);

    // Another active supplier (owned by Beta) is fine.
    app.put(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(form(other.id, "12.5", "PHP"))
        .await
        .assert_redirect();
    assert_eq!(SupplierPrice::find_or_fail(price.id).await?.supplier_id, other.id);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// One per supplier, product and currency
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_clash_names_the_supplier_and_currency(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        beta_buyer,
        ..
    } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;

    let response = app
        .post(url("beta", &bolt))
        .acting_as(&beta_buyer)
        .json(form(acme.id, "13", "php"))
        .await;
    assert_eq!(response.status().as_u16(), 422);
    assert_eq!(
        response.json()["errors"]["currency"][0],
        "Acme Supply already has a PHP price for this product."
    );

    // The same supplier and currency on another product is fine.
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    app.post(url("alpha", &nut))
        .acting_as(&alpha_buyer)
        .json(form(acme.id, "13", "PHP"))
        .await
        .assert_redirect();
    Ok(())
}

/// Tests run on one connection, so this only shows the two saves never end in a 500 or two rows;
/// the product lock and `explain_unique_violation` cover the real race.
#[laravel::test]
async fn two_adds_at_once_save_one_price(app: Application) -> laravel::Result<()> {
    let Setup {
        acme,
        bolt,
        alpha_buyer,
        beta_buyer,
        ..
    } = setup().await?;

    let first = app
        .post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(form(acme.id, "1", "PHP"));
    let second = app
        .post(url("beta", &bolt))
        .acting_as(&beta_buyer)
        .json(form(acme.id, "2", "PHP"));
    let first = laravel::task::spawn(async move { first.await.status().as_u16() });
    let second = laravel::task::spawn(async move { second.await.status().as_u16() });
    let mut statuses = [first.await?, second.await?];
    statuses.sort_unstable();
    assert!(statuses[0] < 400 && statuses[1] == 422, "{statuses:?}");
    assert_eq!(prices_of(&bolt).await?.len(), 1);
    assert_eq!(supplier_price_entries().await?.len(), 1, "only the saved one is logged");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_save_that_changes_nothing_or_fails_logs_nothing(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let before = entries(SupplierPrice::RECORD_TYPE, price.id).await?.len();

    // The same values, "12.50" for the stored 12.5000 and the default unit spelled out.
    app.put(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(with(
            form(acme.id, "12.50", "php"),
            json!({ "unit_id": bolt.purchase_unit_id }),
        ))
        .await
        .assert_redirect();
    assert_eq!(entries(SupplierPrice::RECORD_TYPE, price.id).await?.len(), before);

    app.put(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(form(acme.id, "1.123456", "PHP"))
        .await
        .assert_invalid(&["price"]);
    assert_eq!(entries(SupplierPrice::RECORD_TYPE, price.id).await?.len(), before);
    Ok(())
}

/// The currency isn't a tracked field on its own: it's shown with the price. A change of currency
/// alone must still write one entry ("PHP 12.50" → "USD 12.50").
#[laravel::test]
async fn changing_only_the_currency_writes_one_entry(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let before = entries(SupplierPrice::RECORD_TYPE, price.id).await?.len();

    app.put(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(form(acme.id, "12.5", "USD"))
        .await
        .assert_redirect();
    assert_eq!(SupplierPrice::find_or_fail(price.id).await?.currency, "USD");
    let logged = entries(SupplierPrice::RECORD_TYPE, price.id).await?;
    assert_eq!(logged.len(), before + 1, "the currency change is in History");
    let changes = format!("{:?}", logged.last().unwrap().changes);
    assert!(changes.contains("USD"), "{changes}");
    Ok(())
}

#[laravel::test]
async fn supplier_price_entries_need_suppliers_view_in_the_log_and_on_the_page(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(form(acme.id, "5", "PHP"))
        .await
        .assert_redirect();

    // Administrator and Inventory Manager: no suppliers:view.
    let admin = manager_of(&s.alpha, "Ada Admin", "ada-admin@edges.test").await?;
    assert!(audit_log_rows(&app, &admin, "alpha").await.is_empty());
    let response = app
        .get("/alpha/settings/audit?record_type=supplier_price")
        .acting_as(&admin)
        .await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(rows.is_empty(), "the filter can't reach them: {rows:?}");

    let history = page_history(&app, &admin, format!("/alpha/products/{}", bolt.id)).await;
    assert!(
        history.iter().all(|entry| entry["recordType"] != "supplier_price"),
        "{history:?}"
    );

    let reader = member_in(
        &s.alpha,
        "Rae Reader",
        "rae@edges.test",
        &["purchase_user", access::ADMINISTRATOR],
    )
    .await?;
    let rows = audit_log_rows(&app, &reader, "alpha").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["event"], "created");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Remove
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn removing_a_price_used_on_pos_keeps_the_lines_as_they_were(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let price = supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let draft = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "3", "12.5")]).await?;
    let approved = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "4", "12.5")]).await?;
    set_po_state(&approved, PoState::Approved).await?;
    let lines_before = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::product_id.eq(bolt.id))
        .order_by(PurchaseOrderLine::id)
        .get()
        .await?;

    app.delete(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(SupplierPrice::find(price.id).await?.is_none());

    let lines_after = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::product_id.eq(bolt.id))
        .order_by(PurchaseOrderLine::id)
        .get()
        .await?;
    let shape = |lines: &[PurchaseOrderLine]| -> Vec<(i64, String, i64, String, String)> {
        lines
            .iter()
            .map(|line| {
                (
                    line.id,
                    line.quantity.to_string(),
                    line.unit_id,
                    line.unit_price.to_string(),
                    line.line_total.to_string(),
                )
            })
            .collect()
    };
    assert_eq!(shape(&lines_after), shape(&lines_before));
    assert!(PurchaseOrder::find(draft.id).await?.is_some());

    // Removing it again is a 404, and logs nothing more.
    let logged = entries(SupplierPrice::RECORD_TYPE, price.id).await?.len();
    app.delete(price_url("alpha", &price))
        .acting_as(&alpha_buyer)
        .json(json!({}))
        .await
        .assert_not_found();
    assert_eq!(entries(SupplierPrice::RECORD_TYPE, price.id).await?.len(), logged);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Used by
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn used_by_lists_only_other_active_companies(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        beta_buyer,
        ..
    } = setup().await?;
    let mut closed = gamma().await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "1", "1")]).await?;
    purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;
    let gamma_user = create!(User::factory() { name: "Gia Gamma", email: "gia@edges.test" }).await?;
    purchase_order(&closed, &acme, &gamma_user, vec![po_line(&bolt, "1", "1")]).await?;
    audit::transaction(async || {
        update!(closed { is_active: false }).await?;
        Ok(())
    })
    .await?;

    let names = |rows: Vec<Value>| -> Vec<String> {
        rows[0]["usedBy"]
            .as_array()
            .unwrap()
            .iter()
            .map(|company| company["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let from_alpha = tab_rows(&app, &alpha_buyer, "alpha", &bolt).await.expect("rows");
    assert_eq!(names(from_alpha), ["Beta"], "not Alpha itself, not the closed Gamma");
    let from_beta = tab_rows(&app, &beta_buyer, "beta", &bolt).await.expect("rows");
    assert_eq!(names(from_beta), ["Alpha"]);
    Ok(())
}

#[laravel::test]
async fn used_by_leaves_out_cancelled_orders(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let order = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "1", "1")]).await?;

    let used_by = |rows: Vec<Value>| rows[0]["usedBy"].as_array().unwrap().len();
    let before = tab_rows(&app, &alpha_buyer, "alpha", &bolt).await.expect("rows");
    assert_eq!(used_by(before), 1, "Beta's draft counts");

    set_po_state(&order, PoState::Cancelled).await?;
    let after = tab_rows(&app, &alpha_buyer, "alpha", &bolt).await.expect("rows");
    assert_eq!(used_by(after), 0, "a cancelled order doesn't");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Unit categories and units under a supplier price
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_product_with_supplier_prices_cant_change_unit_category(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP").await?;
    let manager = manager_of(&s.alpha, "Mo Manager", "mo@edges.test").await?;

    let response = app
        .put(format!("/alpha/products/{}", bolt.id))
        .acting_as(&manager)
        .json(edit_form(
            &bolt,
            json!({
                "unit_category_id": UnitCategory::WEIGHT,
                "stock_unit_id": Unit::KG,
                "purchase_unit_id": Unit::KG,
            }),
        ))
        .await;
    assert_eq!(response.status().as_u16(), 422, "{}", response.text());
    assert!(response.json()["errors"].get("unit_category_id").is_some());
    let kept = Product::find_or_fail(bolt.id).await?;
    assert_eq!(kept.unit_category_id, UnitCategory::COUNT);
    Ok(())
}

#[laravel::test]
async fn a_unit_on_a_supplier_price_keeps_its_category_and_factor(app: Application) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        ..
    } = setup().await?;
    let dozen = create!(Unit::factory() { name: "Dozen", factor: Decimal::from(12) }).await?;
    app.post(url("alpha", &bolt))
        .acting_as(&alpha_buyer)
        .json(with(form(acme.id, "100", "PHP"), json!({ "unit_id": dozen.id })))
        .await
        .assert_redirect();
    let manager = manager_of(&s.alpha, "Mo Manager", "mo@edges.test").await?;

    for (category, factor) in [(UnitCategory::WEIGHT, "12"), (UnitCategory::COUNT, "10")] {
        let response = app
            .put(format!("/alpha/units/{}", dozen.id))
            .acting_as(&manager)
            .json(json!({ "unit_category_id": category, "name": "Dozen", "factor": factor }))
            .await;
        assert_eq!(response.status().as_u16(), 422, "{}", response.text());
    }
    let kept = Unit::find_or_fail(dozen.id).await?;
    assert_eq!(
        (kept.unit_category_id, kept.factor.normalized().to_string()),
        (UnitCategory::COUNT, "12".to_owned())
    );
    let status = app
        .delete(format!("/alpha/units/{}", dozen.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .status()
        .as_u16();
    assert_eq!(status, 422);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Purchased
// ---------------------------------------------------------------------------------------------

async fn purchased(app: &Application, user: &User, code: &str, product: &Product) -> Option<Value> {
    let response = app
        .get(format!("/{code}/products/{}", product.id))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.prop("stock").and_then(|stock| stock.get("purchased")).cloned()
}

async fn approve_at(
    order: &PurchaseOrder,
    state: PoState,
    approved_at: laravel::time::Timestamp,
) -> laravel::Result<()> {
    let mut order = set_po_state(order, state).await?;
    audit::transaction(async || {
        update!(order {
            approved_at: Some(approved_at)
        })
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn purchased_counts_the_last_twelve_months_of_approved_received_and_partly_received(
    app: Application,
) -> laravel::Result<()> {
    let Setup {
        s,
        acme,
        bolt,
        alpha_buyer,
        beta_buyer,
        ..
    } = setup().await?;
    app.freeze_second();
    let now = laravel::now();
    let edge = now.minus(12.months()).timestamp();
    let just_before = now.minus(12.months()).minus(1.second()).timestamp();
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;

    let order =
        |quantity: &'static str| purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, quantity, "1")]);
    approve_at(&order("1").await?, PoState::Approved, now.timestamp()).await?;
    approve_at(&order("2").await?, PoState::PartiallyReceived, now.timestamp()).await?;
    approve_at(&order("4").await?, PoState::Received, now.timestamp()).await?;
    approve_at(&order("8").await?, PoState::Approved, edge).await?;
    approve_at(&order("16").await?, PoState::Received, just_before).await?;
    // A cancelled PO keeps its approval date, but doesn't count.
    approve_at(&order("32").await?, PoState::Cancelled, now.timestamp()).await?;
    // Another product's line on an approved PO.
    let mixed = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&nut, "64", "1"), po_line(&bolt, "128", "1")],
    )
    .await?;
    approve_at(&mixed, PoState::Approved, now.timestamp()).await?;
    let beta = purchase_order(&s.beta, &acme, &s.beta_user, vec![po_line(&bolt, "256", "1")]).await?;
    approve_at(&beta, PoState::Approved, now.timestamp()).await?;

    assert_eq!(
        purchased(&app, &alpha_buyer, "alpha", &bolt).await,
        Some(json!("143.000")),
        "1 + 2 + 4 + 8 (at the edge) + 128"
    );
    assert_eq!(
        purchased(&app, &beta_buyer, "beta", &bolt).await,
        Some(json!("256.000"))
    );
    Ok(())
}

#[laravel::test]
async fn purchased_converts_to_a_stock_unit_rounding_half_up_once(app: Application) -> laravel::Result<()> {
    let Setup {
        s, acme, alpha_buyer, ..
    } = setup().await?;
    let dozen = create!(Unit::factory() { name: "Dozen", factor: Decimal::from(12) }).await?;
    let eggs = create!(Product::factory() {
        name: "Eggs",
        sku: "EGG",
        owner_company: &s.alpha,
        stock_unit_id: dozen.id,
        purchase_unit_id: dozen.id,
    })
    .await?;

    // 30.006 pcs = 2.5005 dozen: half up gives 2.501 (half even would give 2.500).
    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![
            po_line(&eggs, "30", "1").in_unit(Unit::PCS),
            po_line(&eggs, "0.006", "1").in_unit(Unit::PCS),
        ],
    )
    .await?;
    set_po_state(&order, PoState::Approved).await?;
    assert_eq!(
        purchased(&app, &alpha_buyer, "alpha", &eggs).await,
        Some(json!("2.501"))
    );

    // Whole dozens add as they are.
    let more = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&eggs, "3", "1")]).await?;
    set_po_state(&more, PoState::Received).await?;
    let other = member_in(&s.alpha, "Ola Buyer", "ola@edges.test", &["purchase_user"]).await?;
    assert_eq!(purchased(&app, &other, "alpha", &eggs).await, Some(json!("5.501")));
    Ok(())
}

#[laravel::test]
async fn purchased_is_absent_without_purchase_orders_view_even_with_orders(app: Application) -> laravel::Result<()> {
    let Setup { s, acme, bolt, .. } = setup().await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "5", "1")]).await?;
    set_po_state(&order, PoState::Approved).await?;
    let no_po = member_with(
        &s.alpha,
        "nopo@edges.test",
        &["purchase_user", "inventory_user"],
        &[(Permission::PurchaseOrdersView, false)],
    )
    .await?;
    let response = app.get(format!("/alpha/products/{}", bolt.id)).acting_as(&no_po).await;
    let page = response.assert_ok().assert_inertia();
    let stock = page.prop("stock").expect("on hand still shows");
    assert!(stock.get("purchased").is_none(), "{stock}");

    // A Service never shows it, even when ordered (a Service may be on a PO line).
    let delivery =
        create!(Product::factory().service() { name: "Delivery", sku: "SVC-DEL", owner_company: &s.alpha }).await?;
    let service_order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&delivery, "1", "1")]).await?;
    set_po_state(&service_order, PoState::Approved).await?;
    let buyer = member_in(&s.alpha, "Ola Buyer", "ola@edges.test", &["purchase_user"]).await?;
    let response = app
        .get(format!("/alpha/products/{}", delivery.id))
        .acting_as(&buyer)
        .await;
    response.assert_ok().assert_inertia().missing("stock");
    Ok(())
}

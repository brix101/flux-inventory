//! Sprint 17 slice B1, pricelists core, edge cases added by the tester: values right at the
//! database checks, All products rules, History for kind, date and minimum changes (and none for
//! a no-op or failed save), deleting a pricelist with its rules, a third company never seeing the
//! entries, and the order of the companies a pricelist is used by.

use crate::support::{
    customer, entries, gamma, member_in, pricelist, product, rule, set_customer_pricelist, two_companies,
};
use app::access;
use app::audit;
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{AuditLog, Company, Pricelist, PricelistItem, PricelistItemKind, Product, User};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn number(text: &str) -> Decimal {
    text.parse().expect("a number")
}

fn day(text: &str) -> Date {
    text.parse().expect("a date")
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn acting_in(company: &Company, user: &User) {
    laravel::context::add_hidden("company_id", company.id);
    audit::act_as(user);
}

fn changes_of(log: &AuditLog) -> Vec<(String, Option<String>, Option<String>)> {
    log.changes
        .0
        .iter()
        .map(|change| (change.field.clone(), change.old.clone(), change.new.clone()))
        .collect()
}

fn change(field: &str, old: Option<&str>, new: Option<&str>) -> (String, Option<String>, Option<String>) {
    (field.to_owned(), old.map(str::to_owned), new.map(str::to_owned))
}

/// A rule written straight through the model.
async fn add_rule(
    list: &Pricelist,
    product: Option<&Product>,
    kind: PricelistItemKind,
    value: &str,
    min_quantity: &str,
) -> laravel::Result<PricelistItem> {
    let fixed = kind == PricelistItemKind::Fixed;
    let value = number(value);
    let min_quantity = number(min_quantity);
    audit::transaction(async || {
        create!(PricelistItem {
            pricelist_id: list.id,
            product_id: product.map(|product| product.id),
            min_quantity: min_quantity.clone(),
            kind: kind,
            fixed_price: fixed.then(|| value.clone()),
            discount: (!fixed).then(|| value.clone()),
            position: 0,
        })
        .await
    })
    .await
}

async fn stored(item: &PricelistItem) -> laravel::Result<PricelistItem> {
    PricelistItem::find_or_fail(item.id).await
}

// ---------------------------------------------------------------------------------------------
// Values right at the checks
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn edge_values_at_the_database_checks(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    use PricelistItemKind::{Discount, Fixed};

    // Discounts of exactly 0 and 100 are rules; so is a fixed price of 0 and a minimum of 0.
    let zero = add_rule(&list, None, Discount, "0", "0").await?;
    assert_eq!(
        stored(&zero).await?.discount.map(|d| d.to_string()).as_deref(),
        Some("0.00")
    );
    let all = add_rule(&list, None, Discount, "100", "0").await?;
    assert_eq!(
        stored(&all).await?.discount.map(|d| d.to_string()).as_deref(),
        Some("100.00")
    );
    let free = add_rule(&list, Some(&bolt), Fixed, "0", "0").await?;
    let free = stored(&free).await?;
    assert_eq!(free.fixed_price.map(|p| p.to_string()).as_deref(), Some("0.0000"));
    assert_eq!(free.min_quantity.to_string(), "0.000");

    // Postgres rounds to the column's scale before the check sees the value: 100.001 is stored as
    // 100.00 and passes, 100.005 becomes 100.01 and is refused. The rules page (slice B3) must
    // refuse a third decimal itself.
    let rounded = add_rule(&list, None, Discount, "100.001", "0").await?;
    assert_eq!(
        stored(&rounded).await?.discount.map(|d| d.to_string()).as_deref(),
        Some("100.00")
    );
    assert!(check_violation(add_rule(&list, None, Discount, "100.005", "0").await));
    assert!(check_violation(add_rule(&list, None, Discount, "-0.005", "0").await));
    // -0.004 rounds to 0.00 (or -0.00), which the check takes as 0.
    let tiny = add_rule(&list, None, Discount, "-0.004", "0").await?;
    assert!(stored(&tiny).await?.discount.expect("a discount").is_zero());

    // The largest values the columns hold.
    let big = add_rule(&list, Some(&bolt), Fixed, "9999999999.9999", "99999999999.999").await?;
    let big = stored(&big).await?;
    assert_eq!(
        big.fixed_price.map(|p| p.to_string()).as_deref(),
        Some("9999999999.9999")
    );
    assert_eq!(big.min_quantity.to_string(), "99999999999.999");
    // One step past them doesn't fit.
    assert!(add_rule(&list, Some(&bolt), Fixed, "10000000000", "0").await.is_err());
    assert!(add_rule(&list, Some(&bolt), Fixed, "1", "100000000000").await.is_err());

    // One day long: from and to the same day.
    let mut item = add_rule(&list, Some(&bolt), Fixed, "5", "10").await?;
    audit::transaction(async || {
        update!(item {
            valid_from: Some(day("2026-06-01")),
            valid_to: Some(day("2026-06-01")),
        })
        .await
    })
    .await?;
    let saved = stored(&item).await?;
    assert_eq!(saved.valid_from, saved.valid_to);

    // A rule whose pricelist doesn't exist is refused by the key.
    let missing = Pricelist {
        id: list.id + 1000,
        ..list.clone()
    };
    assert!(add_rule(&missing, None, Discount, "5", "0").await.is_err());

    Ok(())
}

#[laravel::test]
async fn a_failed_rule_save_writes_no_history(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    acting_in(&s.alpha, &s.alpha_user);
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    let before = AuditLog::query().count().await?;

    assert!(check_violation(
        add_rule(&list, None, PricelistItemKind::Discount, "150", "0").await
    ));
    assert!(check_violation(
        add_rule(&list, None, PricelistItemKind::Fixed, "-1", "0").await
    ));
    assert_eq!(AuditLog::query().count().await?, before, "a refused rule left history");

    let mut item = add_rule(&list, None, PricelistItemKind::Discount, "10", "0").await?;
    let after_create = AuditLog::query().count().await?;
    let refused = audit::transaction(async || {
        update!(item {
            valid_from: Some(day("2026-07-01")),
            valid_to: Some(day("2026-06-01")),
        })
        .await
    })
    .await;
    assert!(check_violation(refused));
    assert_eq!(AuditLog::query().count().await?, after_create);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// All products rules
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn all_products_rules_sit_beside_product_rules_and_read_as_all_products(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    acting_in(&s.alpha, &s.alpha_user);
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![
            rule(None).discount("10"),
            rule(None).discount("15").min("100"),
            rule(None).fixed("7").min("1000"),
            rule(Some(&bolt)).fixed("9"),
        ],
    )
    .await?;

    let rules = PricelistItem::query()
        .filter(PricelistItem::pricelist_id.eq(list.id))
        .order_by(PricelistItem::position)
        .get()
        .await?;
    let read: Vec<(Option<i64>, String)> = rules
        .iter()
        .map(|rule| (rule.product_id, rule.min_quantity.normalized().to_string()))
        .collect();
    assert_eq!(
        read,
        [
            (None, "0".to_owned()),
            (None, "100".to_owned()),
            (None, "1000".to_owned()),
            (Some(bolt.id), "0".to_owned()),
        ],
        "several All products rules may sit together"
    );
    // A fixed price for every product is a rule like any other.
    assert_eq!(rules[2].kind, PricelistItemKind::Fixed);
    let logged = entries("pricelist_item", rules[2].id).await?;
    assert_eq!(logged[0].record_label, "All products");
    assert_eq!(
        changes_of(&logged[0]),
        [
            change("Minimum quantity", None, Some("1000")),
            change("Fixed price", None, Some("7.00")),
        ]
    );

    // All products → one product reads the other way round.
    let mut first = rules[0].clone();
    audit::transaction(async || {
        update!(first {
            product_id: Some(bolt.id)
        })
        .await
    })
    .await?;
    let changed = entries("pricelist_item", first.id).await?.pop().expect("the change");
    assert_eq!(changed.record_label, "Hex bolt M8");
    assert_eq!(
        changes_of(&changed),
        [change("Product", Some("All products"), Some("Hex bolt M8"))]
    );

    // A product a rule names can't be deleted from under it.
    let deleted = audit::transaction(async || bolt.clone().delete().await).await;
    assert!(
        deleted.is_err_and(|error| error.to_string().contains("pricelist_items_product_id_foreign")),
        "a product a pricelist rule names was deleted, or refused for another reason"
    );
    assert!(Product::find(bolt.id).await?.is_some());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_kind_change_and_date_changes_are_logged_on_the_rule(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    acting_in(&s.alpha, &s.alpha_user);
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![rule(Some(&bolt)).discount("10").from("2026-06-01").to("2026-06-30")],
    )
    .await?;
    let mut item = PricelistItem::query()
        .filter(PricelistItem::pricelist_id.eq(list.id))
        .first_or_fail()
        .await?;

    // Discount → fixed price.
    audit::transaction(async || {
        update!(item {
            kind: PricelistItemKind::Fixed,
            discount: None,
            fixed_price: Some(number("9.5")),
        })
        .await
    })
    .await?;
    let log = entries("pricelist_item", item.id).await?.pop().expect("an entry");
    assert_eq!(log.event, "updated");
    assert_eq!(log.subject_type, "pricelist");
    assert_eq!(log.subject_id, list.id);
    assert_eq!(
        changes_of(&log),
        [
            change("Fixed price", None, Some("9.50")),
            change("Discount", Some("10%"), None),
        ]
    );

    // The dates move, then one is cleared.
    audit::transaction(async || {
        update!(item {
            valid_from: Some(day("2026-07-01")),
            valid_to: Some(day("2026-07-31")),
        })
        .await
    })
    .await?;
    let log = entries("pricelist_item", item.id).await?.pop().expect("an entry");
    assert_eq!(
        changes_of(&log),
        [
            change("Valid from", Some("2026-06-01"), Some("2026-07-01")),
            change("Valid to", Some("2026-06-30"), Some("2026-07-31")),
        ]
    );
    audit::transaction(async || update!(item { valid_to: None }).await).await?;
    let log = entries("pricelist_item", item.id).await?.pop().expect("an entry");
    assert_eq!(changes_of(&log), [change("Valid to", Some("2026-07-31"), None)]);

    // A minimum from 0, then back to 0.
    audit::transaction(async || {
        update!(item {
            min_quantity: number("12.5")
        })
        .await
    })
    .await?;
    let log = entries("pricelist_item", item.id).await?.pop().expect("an entry");
    assert_eq!(changes_of(&log), [change("Minimum quantity", Some("0"), Some("12.5"))]);
    audit::transaction(async || {
        update!(item {
            min_quantity: number("0")
        })
        .await
    })
    .await?;
    let log = entries("pricelist_item", item.id).await?.pop().expect("an entry");
    assert_eq!(changes_of(&log), [change("Minimum quantity", Some("12.5"), Some("0"))]);

    // Saving the same values again writes nothing.
    let count = entries("pricelist_item", item.id).await?.len();
    let mut same = PricelistItem::find_or_fail(item.id).await?;
    audit::transaction(async || {
        update!(same {
            kind: PricelistItemKind::Fixed,
            fixed_price: Some(number("9.5000")),
            valid_from: Some(day("2026-07-01")),
            valid_to: None,
            min_quantity: number("0.000"),
        })
        .await
    })
    .await?;
    assert_eq!(
        entries("pricelist_item", item.id).await?.len(),
        count,
        "a no-op save was logged"
    );

    Ok(())
}

#[laravel::test]
async fn deleting_an_unused_pricelist_logs_it_once_and_not_its_rules(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    acting_in(&s.beta, &s.beta_user);
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![rule(None).discount("10"), rule(Some(&bolt)).fixed("9")],
    )
    .await?;
    let rule_ids = PricelistItem::query()
        .filter(PricelistItem::pricelist_id.eq(list.id))
        .pluck(PricelistItem::id)
        .await?;
    assert_eq!(rule_ids.len(), 2);

    audit::transaction(async || list.clone().delete().await).await?;

    let logged = entries("pricelist", list.id).await?;
    let deleted: Vec<&AuditLog> = logged.iter().filter(|log| log.event == "deleted").collect();
    assert_eq!(deleted.len(), 1, "one entry for the delete");
    assert_eq!(deleted[0].company_id, Some(s.beta.id));
    assert_eq!(deleted[0].owner_company_id, Some(s.alpha.id));
    for id in rule_ids {
        let rule_logs = entries("pricelist_item", id).await?;
        assert!(
            rule_logs.iter().all(|log| log.event != "deleted"),
            "rule {id} was logged one by one"
        );
        assert!(PricelistItem::find(id).await?.is_none());
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A third company never sees the entries
// ---------------------------------------------------------------------------------------------

async fn audit_page(app: &Application, user: &User, url: &str) -> (Vec<Value>, Vec<String>) {
    let response = app.get(url).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let actors = page
        .prop("users")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|option| option["label"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    (rows, actors)
}

#[laravel::test]
async fn gamma_never_sees_a_pricelist_alpha_owns_and_beta_edits(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let readers = [access::ADMINISTRATOR, "sales_own"];
    let gil = member_in(&gamma, "Gil Gamma", "gil@pricelist-edges.test", &readers).await?;
    let ada = member_in(&s.alpha, "Ada Alpha", "ada@pricelist-edges.test", &readers).await?;
    let pia = create!(User::factory() { name: "Pia Prices", email: "pia@pricelist-edges.test" }).await?;

    let mut list = pricelist(&s.alpha, "PHP", vec![]).await?;
    // Gamma uses the pricelist for one of its customers (set by someone else): still not Gamma's
    // history.
    let cora = customer(&s.alpha, "Cora Customer").await?;
    set_customer_pricelist(&gamma, &cora, Some(&list)).await?;
    acting_in(&s.beta, &pia);
    audit::transaction(async || update!(list { name: "Retail 2027" }).await).await?;
    add_rule(&list, None, PricelistItemKind::Discount, "5", "0").await?;
    audit::transaction(async || update!(list { active: false }).await).await?;

    for url in [
        "/gamma/settings/audit",
        "/gamma/settings/audit?record_type=pricelist",
        "/gamma/settings/audit?record_type=pricelist_item",
        "/gamma/settings/audit?event=pricelist.archived",
    ] {
        let (rows, actors) = audit_page(&app, &gil, url).await;
        assert!(
            rows.iter()
                .all(|row| row["recordType"] != "pricelist" && row["recordType"] != "pricelist_item"),
            "{url}: {rows:?}"
        );
        assert!(!actors.contains(&"Pia Prices".to_owned()), "{url}: actors {actors:?}");
    }
    let (rows, _) = audit_page(&app, &gil, &format!("/gamma/settings/audit?user={}", pia.id)).await;
    assert!(
        rows.iter()
            .all(|row| row["recordType"] != "pricelist" && row["recordType"] != "pricelist_item"),
        "{rows:?}"
    );

    // Nor in Gamma's export, while the owner's lists all four (the create, made outside any
    // company, lists in the owner's log too).
    let filters: AuditFilters = serde_json::from_value(json!({})).expect("filters");
    for (company, reader, expected) in [(&gamma, &gil, 0), (&s.alpha, &ada, 4)] {
        let sheet = audit_exports::sheet(company, &filters, Visible::to(reader, company).await?).await?;
        let column = sheet
            .columns
            .iter()
            .position(|column| column.header == "Record type")
            .expect("a Record type column");
        let found = sheet
            .rows
            .iter()
            .filter(|row| matches!(&row[column], Cell::Text(text) if text.starts_with("Pricelist")))
            .count();
        assert_eq!(found, expected, "{} export", company.name);
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Used by
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn used_by_lists_other_companies_by_name_once_each(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Created in the opposite order of their names.
    let zeta = create!(Company::factory() { name: "Zeta", code: "zeta" }).await?;
    let delta = create!(Company::factory() { name: "Delta", code: "delta" }).await?;
    let cora = customer(&s.alpha, "Cora Customer").await?;
    let dan = customer(&s.alpha, "Dan Customer").await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;

    set_customer_pricelist(&zeta, &cora, Some(&list)).await?;
    set_customer_pricelist(&zeta, &dan, Some(&list)).await?;
    set_customer_pricelist(&delta, &cora, Some(&list)).await?;
    set_customer_pricelist(&s.alpha, &cora, Some(&list)).await?;

    let names = |companies: Vec<Company>| companies.into_iter().map(|c| c.name).collect::<Vec<_>>();
    assert_eq!(names(list.used_by_companies(s.alpha.id).await?), ["Delta", "Zeta"]);
    assert_eq!(names(list.used_by_companies(zeta.id).await?), ["Alpha", "Delta"]);
    assert_eq!(names(list.used_by_companies(delta.id).await?), ["Alpha", "Zeta"]);
    // Beta gives it to nobody: everyone else is listed.
    assert_eq!(
        names(list.used_by_companies(s.beta.id).await?),
        ["Alpha", "Delta", "Zeta"]
    );

    let mut ids = Pricelist::customer_company_ids(list.id, s.alpha.id).await?;
    ids.sort_unstable();
    ids.dedup();
    let mut expected = vec![zeta.id, delta.id];
    expected.sort_unstable();
    assert_eq!(ids, expected, "never the asking company");

    Ok(())
}

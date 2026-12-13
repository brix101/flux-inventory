//! Sprint 17 slice B1, pricelists core: the schema's checks, shared history listed in the editing
//! and the owning company's Audit logs and hidden without `pricelists:view`, rules on their
//! pricelist's History, a customer's pricelist in each company's contact settings, used by, the
//! labels, and the routes answering 404 until slice B3 lands.

use crate::support::{
    TwoCompanies, assert_cannot_reach, customer, entries, gamma, member_in, override_access, pricelist, product,
    put_in_groups, rule, set_customer_pricelist, two_companies,
};
use app::access::{self, Permission};
use app::audit;
use app::export::Cell;
use app::http::handlers::settings::audit_exports;
use app::http::handlers::settings::audit_logs::{AuditFilters, Visible};
use app::models::{AuditLog, Company, CompanyPartner, Pricelist, PricelistItem, PricelistItemKind, Product, User};
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

/// `restrict_on_delete` raises Postgres' `restrict_violation` (23001), which
/// `db::is_foreign_key_violation` (23503) doesn't recognise: match the constraint's message.
fn is_restricted(error: &laravel::Error, constraint: &str) -> bool {
    let message = error.to_string();
    message.contains("violates RESTRICT setting of foreign key constraint") && message.contains(constraint)
}

/// Writes that follow are made by `user` from `company`, as a request there would make them.
fn acting_in(company: &Company, user: &User) {
    laravel::context::add_hidden("company_id", company.id);
    audit::act_as(user);
}

fn day(text: &str) -> Date {
    text.parse().expect("a date")
}

fn number(text: &str) -> Decimal {
    text.parse().expect("a number")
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

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// A rule of `pricelist` written straight through the model, every column given.
struct RawRule {
    kind: PricelistItemKind,
    fixed_price: Option<&'static str>,
    discount: Option<&'static str>,
    min_quantity: &'static str,
    valid_from: Option<&'static str>,
    valid_to: Option<&'static str>,
    position: i32,
}

const FIXED: RawRule = RawRule {
    kind: PricelistItemKind::Fixed,
    fixed_price: Some("12.5"),
    discount: None,
    min_quantity: "0",
    valid_from: None,
    valid_to: None,
    position: 0,
};

async fn raw_rule(pricelist: &Pricelist, product: Option<&Product>, rule: RawRule) -> laravel::Result<PricelistItem> {
    audit::transaction(async || {
        create!(PricelistItem {
            pricelist_id: pricelist.id,
            product_id: product.map(|product| product.id),
            min_quantity: number(rule.min_quantity),
            kind: rule.kind,
            fixed_price: rule.fixed_price.map(number),
            discount: rule.discount.map(number),
            valid_from: rule.valid_from.map(day),
            valid_to: rule.valid_to.map(day),
            position: rule.position,
        })
        .await
    })
    .await
}

// ---------------------------------------------------------------------------------------------
// The schema
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_database_refuses_bad_pricelists_and_rules(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;

    // Exactly one of the price and the discount, the one the kind names.
    for bad in [
        RawRule {
            fixed_price: None,
            ..FIXED
        },
        RawRule {
            discount: Some("10"),
            ..FIXED
        },
        RawRule {
            kind: PricelistItemKind::Discount,
            ..FIXED
        },
        RawRule {
            kind: PricelistItemKind::Discount,
            fixed_price: None,
            ..FIXED
        },
        RawRule {
            kind: PricelistItemKind::Discount,
            discount: Some("10"),
            ..FIXED
        },
    ] {
        assert!(check_violation(raw_rule(&list, Some(&bolt), bad).await));
    }
    raw_rule(&list, Some(&bolt), FIXED).await?;
    raw_rule(
        &list,
        None,
        RawRule {
            kind: PricelistItemKind::Discount,
            fixed_price: None,
            discount: Some("10"),
            ..FIXED
        },
    )
    .await?;
    // A kind the app doesn't know.
    let id = list.id;
    let unknown = db::query!(
        "insert into pricelist_items (pricelist_id, kind, discount, min_quantity, position, created_at, updated_at) \
         values ({id}, 'percent', 10, 0, 0, now(), now())"
    )
    .insert()
    .await;
    assert!(check_violation(unknown));

    // A discount from 0 to 100.
    let discount = |percent: &'static str| RawRule {
        kind: PricelistItemKind::Discount,
        fixed_price: None,
        discount: Some(percent),
        ..FIXED
    };
    assert!(check_violation(raw_rule(&list, None, discount("-0.01")).await));
    assert!(check_violation(raw_rule(&list, None, discount("100.01")).await));
    raw_rule(&list, None, discount("0")).await?;
    raw_rule(&list, None, discount("100")).await?;

    // No negative price, minimum quantity or position.
    let negative = [
        RawRule {
            fixed_price: Some("-0.0001"),
            ..FIXED
        },
        RawRule {
            min_quantity: "-0.001",
            ..FIXED
        },
        RawRule { position: -1, ..FIXED },
    ];
    for bad in negative {
        assert!(check_violation(raw_rule(&list, Some(&bolt), bad).await));
    }
    raw_rule(
        &list,
        Some(&bolt),
        RawRule {
            fixed_price: Some("0"),
            ..FIXED
        },
    )
    .await?;

    // From on or before to; either may be empty.
    let dated = |from: Option<&'static str>, to: Option<&'static str>| RawRule {
        valid_from: from,
        valid_to: to,
        ..FIXED
    };
    assert!(check_violation(
        raw_rule(&list, Some(&bolt), dated(Some("2026-06-02"), Some("2026-06-01"))).await
    ));
    raw_rule(&list, Some(&bolt), dated(Some("2026-06-01"), Some("2026-06-01"))).await?;
    raw_rule(&list, Some(&bolt), dated(Some("2026-06-01"), None)).await?;
    raw_rule(&list, Some(&bolt), dated(None, Some("2026-06-01"))).await?;

    // A name that isn't blank, up to 64 characters, and a three-letter currency code.
    let named = async |name: String, currency: &str| {
        audit::transaction(async || {
            create!(Pricelist {
                name: name.clone(),
                currency: currency,
                owner_company_id: s.alpha.id,
            })
            .await
        })
        .await
    };
    assert!(check_violation(named("   ".to_owned(), "PHP").await));
    // Longer names don't fit the column.
    assert!(named("é".repeat(65), "PHP").await.is_err());
    assert!(check_violation(named("Retail".to_owned(), "php").await));
    assert!(check_violation(named("Retail".to_owned(), "PH").await));
    named("é".repeat(64), "USD").await?;

    Ok(())
}

#[laravel::test]
async fn a_new_pricelist_is_active_and_keeps_its_rules_in_order(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let list = pricelist(
        &s.alpha,
        "PHP",
        vec![
            rule(None).discount("10"),
            rule(Some(&bolt))
                .fixed("9.5")
                .min("100")
                .from("2026-06-01")
                .to("2026-06-30"),
        ],
    )
    .await?;

    let saved = Pricelist::find_or_fail(list.id).await?;
    assert!(saved.active);
    assert_eq!(saved.currency, "PHP");
    assert_eq!(saved.owner_company_id, s.alpha.id);

    let rules = PricelistItem::query()
        .filter(PricelistItem::pricelist_id.eq(list.id))
        .order_by(PricelistItem::position)
        .get()
        .await?;
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].product_id, None);
    assert_eq!(rules[0].kind, PricelistItemKind::Discount);
    assert_eq!(rules[0].discount, Some(number("10")));
    assert_eq!(rules[0].fixed_price, None);
    assert_eq!(rules[0].min_quantity, number("0"));
    assert_eq!(rules[1].product_id, Some(bolt.id));
    assert_eq!(rules[1].kind, PricelistItemKind::Fixed);
    assert_eq!(rules[1].fixed_price, Some(number("9.5")));
    assert_eq!(rules[1].min_quantity, number("100"));
    assert_eq!(rules[1].valid_from, Some(day("2026-06-01")));
    assert_eq!(rules[1].valid_to, Some(day("2026-06-30")));

    Ok(())
}

#[laravel::test]
async fn a_pricelist_in_use_cannot_be_deleted_and_an_unused_one_takes_its_rules(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let cora = customer(&s.alpha, "Cora Customer").await?;
    let used = pricelist(&s.alpha, "PHP", vec![rule(None).discount("10")]).await?;
    let unused = pricelist(&s.alpha, "PHP", vec![rule(None).discount("5")]).await?;
    set_customer_pricelist(&s.beta, &cora, Some(&used)).await?;

    let deleted = audit::transaction(async || used.clone().delete().await).await;
    assert!(
        deleted.is_err_and(|error| is_restricted(&error, "company_partners_pricelist_id_foreign")),
        "a pricelist a company gives a customer was deleted"
    );
    assert!(Pricelist::find(used.id).await?.is_some());

    audit::transaction(async || unused.clone().delete().await).await?;
    let left = PricelistItem::query()
        .filter(PricelistItem::pricelist_id.eq(unused.id))
        .count()
        .await?;
    assert_eq!(left, 0);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

/// Members of each company who read its Audit log and see pricelists, a Beta pricelist editor, and
/// Gamma, a third company.
struct Logs {
    s: TwoCompanies,
    gamma: Company,
    alpha_reader: User,
    beta_reader: User,
    gamma_reader: User,
}

async fn logs() -> laravel::Result<Logs> {
    let s = two_companies().await?;
    let gamma = gamma().await?;
    let readers = [access::ADMINISTRATOR, "sales_own"];
    let alpha_reader = member_in(&s.alpha, "Ada Alpha", "ada@pricelists.test", &readers).await?;
    let beta_reader = member_in(&s.beta, "Ben Beta", "ben@pricelists.test", &readers).await?;
    let gamma_reader = member_in(&gamma, "Gil Gamma", "gil@pricelists.test", &readers).await?;
    Ok(Logs {
        s,
        gamma,
        alpha_reader,
        beta_reader,
        gamma_reader,
    })
}

/// The Audit log rows of `company` as `user` sees them.
async fn audit_rows(app: &Application, user: &User, company: &Company) -> Vec<Value> {
    let response = app
        .get(format!("/{}/settings/audit", company.code))
        .acting_as(user)
        .await;
    let page = response.assert_ok().assert_inertia();
    page.prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn ids_of(rows: &[Value], record_type: &str) -> Vec<i64> {
    rows.iter()
        .filter(|row| row["recordType"] == record_type)
        .filter_map(|row| row["id"].as_i64())
        .collect()
}

#[laravel::test]
async fn an_edit_from_beta_shows_once_in_beta_and_in_the_owners_log(app: Application) -> laravel::Result<()> {
    let Logs {
        s,
        gamma,
        alpha_reader,
        beta_reader,
        gamma_reader,
    } = logs().await?;
    let mut list = pricelist(&s.alpha, "PHP", vec![]).await?;

    acting_in(&s.beta, &s.beta_user);
    audit::transaction(async || update!(list { name: "Wholesale 2027" }).await).await?;
    let item = raw_rule(
        &list,
        None,
        RawRule {
            kind: PricelistItemKind::Discount,
            fixed_price: None,
            discount: Some("12.5"),
            ..FIXED
        },
    )
    .await?;

    let renamed = entries("pricelist", list.id).await?;
    let renamed = renamed.last().expect("the rename");
    assert_eq!(renamed.event, "updated");
    assert_eq!(renamed.company_id, Some(s.beta.id));
    assert_eq!(renamed.owner_company_id, Some(s.alpha.id));
    assert_eq!(renamed.user_name, "Bea Member");
    assert_eq!(
        changes_of(renamed),
        [change("Name", Some("Wholesale"), Some("Wholesale 2027"))]
    );
    let added = entries("pricelist_item", item.id).await?;
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].company_id, Some(s.beta.id));
    assert_eq!(added[0].owner_company_id, Some(s.alpha.id));

    // One entry each, listed in Beta's log and Alpha's, never in Gamma's.
    for (reader, company, sees) in [
        (&beta_reader, &s.beta, true),
        (&alpha_reader, &s.alpha, true),
        (&gamma_reader, &gamma, false),
    ] {
        let rows = audit_rows(&app, reader, company).await;
        let times = usize::from(sees);
        let count = |kind: &str, id: i64| ids_of(&rows, kind).iter().filter(|row| **row == id).count();
        assert_eq!(count("pricelist", renamed.id), times, "{} pricelist", company.name);
        assert_eq!(count("pricelist_item", added[0].id), times, "{} rule", company.name);
        if !sees {
            assert!(ids_of(&rows, "pricelist").is_empty(), "{} pricelist", company.name);
        }
    }
    // Alpha's log names the company the edit was made in.
    let rows = audit_rows(&app, &alpha_reader, &s.alpha).await;
    let row = rows
        .iter()
        .find(|row| row["id"].as_i64() == Some(renamed.id))
        .expect("the rename in Alpha's log");
    assert_eq!(row["madeIn"], "Beta");

    Ok(())
}

#[laravel::test]
async fn rules_write_their_history_on_the_pricelist(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    acting_in(&s.alpha, &s.alpha_user);
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    let mut item = raw_rule(
        &list,
        Some(&bolt),
        RawRule {
            min_quantity: "100",
            valid_from: Some("2026-06-01"),
            ..FIXED
        },
    )
    .await?;
    let all = raw_rule(
        &list,
        None,
        RawRule {
            kind: PricelistItemKind::Discount,
            fixed_price: None,
            discount: Some("10"),
            position: 1,
            ..FIXED
        },
    )
    .await?;

    let created = entries("pricelist_item", item.id).await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].event, "created");
    assert_eq!(created[0].record_label, "Hex bolt M8");
    assert_eq!(created[0].subject_type, "pricelist");
    assert_eq!(created[0].subject_id, list.id);
    assert_eq!(
        changes_of(&created[0]),
        [
            change("Product", None, Some("Hex bolt M8")),
            change("Minimum quantity", None, Some("100")),
            change("Fixed price", None, Some("12.50")),
            change("Valid from", None, Some("2026-06-01")),
        ]
    );
    let created = entries("pricelist_item", all.id).await?;
    assert_eq!(created[0].record_label, PricelistItem::ALL_PRODUCTS);
    assert_eq!(changes_of(&created[0]), [change("Discount", None, Some("10%"))]);

    // Turning a fixed price into a discount, for every product.
    audit::transaction(async || {
        update!(item {
            product_id: None,
            kind: PricelistItemKind::Discount,
            fixed_price: None,
            discount: Some(number("7.25")),
            valid_to: Some(day("2026-12-31")),
        })
        .await
    })
    .await?;
    let changed = entries("pricelist_item", item.id).await?;
    let changed = changed.last().expect("the change");
    assert_eq!(changed.event, "updated");
    assert_eq!(changed.record_label, PricelistItem::ALL_PRODUCTS);
    assert_eq!(
        changes_of(changed),
        [
            change("Product", Some("Hex bolt M8"), Some("All products")),
            change("Fixed price", Some("12.50"), None),
            change("Discount", None, Some("7.25%")),
            change("Valid to", None, Some("2026-12-31")),
        ]
    );

    // Every company's History of the pricelist shows its rules, as a shared record's.
    let gamma = gamma().await?;
    let history = audit::history(gamma.id, "pricelist", list.id).await?;
    let types: Vec<Value> = history
        .iter()
        .map(|entry| serde_json::to_value(entry).expect("json")["recordType"].clone())
        .collect();
    assert_eq!(types.iter().filter(|kind| *kind == "pricelist_item").count(), 3);
    assert_eq!(types.iter().filter(|kind| *kind == "pricelist").count(), 1);

    Ok(())
}

#[laravel::test]
async fn archiving_a_pricelist_names_the_step_and_an_owner_change_names_the_companies(
    _app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    acting_in(&s.alpha, &s.alpha_user);
    let mut list = pricelist(&s.alpha, "PHP", vec![]).await?;

    let created = entries("pricelist", list.id).await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].event, "created");
    assert_eq!(
        changes_of(&created[0]),
        [
            change("Name", None, Some("Wholesale")),
            change("Currency", None, Some("PHP")),
            change("Active", None, Some("Yes")),
            change("Owner", None, Some("Alpha")),
        ]
    );

    audit::transaction(async || update!(list { active: false }).await).await?;
    audit::transaction(async || update!(list { active: true }).await).await?;
    audit::transaction(async || {
        update!(list {
            owner_company_id: s.beta.id
        })
        .await
    })
    .await?;
    let events: Vec<(String, Vec<_>)> = entries("pricelist", list.id)
        .await?
        .iter()
        .skip(1)
        .map(|log| (log.event.clone(), changes_of(log)))
        .collect();
    assert_eq!(
        events,
        [
            (
                "pricelist.archived".to_owned(),
                vec![change("Active", Some("Yes"), Some("No"))]
            ),
            (
                "pricelist.restored".to_owned(),
                vec![change("Active", Some("No"), Some("Yes"))]
            ),
            ("updated".to_owned(), vec![change("Owner", Some("Alpha"), Some("Beta"))]),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_customers_pricelist_is_logged_in_the_companys_contact_settings(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let cora = customer(&s.alpha, "Cora Customer").await?;
    let list = pricelist(&s.alpha, "PHP", vec![rule(None).discount("10")]).await?;
    acting_in(&s.beta, &s.beta_user);

    let row = set_customer_pricelist(&s.beta, &cora, Some(&list)).await?;
    assert_eq!(row.pricelist_id, Some(list.id));
    set_customer_pricelist(&s.beta, &cora, None).await?;
    assert_eq!(
        CompanyPartner::for_company(s.beta.id, cora.id)
            .await?
            .and_then(|row| row.pricelist_id),
        None
    );

    let logged = entries(CompanyPartner::RECORD_TYPE, row.id).await?;
    let logged: Vec<_> = logged
        .iter()
        .map(|log| {
            (
                log.event.as_str(),
                log.company_id,
                log.subject_type.as_str(),
                changes_of(log),
            )
        })
        .collect();
    assert_eq!(
        logged,
        [
            (
                "updated",
                Some(s.beta.id),
                "partner",
                vec![change("Pricelist", None, Some("Wholesale"))]
            ),
            (
                "updated",
                Some(s.beta.id),
                "partner",
                vec![change("Pricelist", Some("Wholesale"), None)]
            ),
        ]
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The Audit log without `pricelists:view`
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_audit_log_shows_pricelists_only_with_pricelists_view(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = access::ADMINISTRATOR;
    let without = member_in(&s.alpha, "Nora Noprice", "nora@pricelists.test", &[admin]).await?;
    let with = member_in(&s.alpha, "Wes Withprice", "wes@pricelists.test", &[admin, "sales_own"]).await?;
    let denied = member_in(&s.alpha, "Dee Denied", "dee@pricelists.test", &[admin, "sales_own"]).await?;
    override_access(&s.alpha, &denied, &[(Permission::PricelistsView, false)]).await?;
    // An actor whose only entries in Alpha's log are on a pricelist: one made in Beta on a
    // pricelist Alpha owns.
    let rae = create!(User::factory() { name: "Rae Prices", email: "rae@pricelists.test" }).await?;
    let mut list = pricelist(&s.alpha, "PHP", vec![]).await?;
    acting_in(&s.beta, &rae);
    raw_rule(&list, None, FIXED).await?;
    audit::transaction(async || update!(list { active: false }).await).await?;

    let types = ["pricelist".to_owned(), "pricelist_item".to_owned()];
    for (user, sees) in [(&without, false), (&denied, false), (&with, true)] {
        let response = app.get("/alpha/settings/audit").acting_as(user).await;
        let page = response.assert_ok().assert_inertia();
        let rows = page
            .prop("entries.data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let kinds: Vec<String> = rows
            .iter()
            .filter_map(|row| row["recordType"].as_str().map(str::to_owned))
            .collect();
        let who = &user.name;
        for kind in &types {
            assert_eq!(kinds.contains(kind), sees, "{who}: rows {kind}");
            assert_eq!(
                strings(page.prop("recordTypes")).contains(kind),
                sees,
                "{who}: filter {kind}"
            );
        }
        assert_eq!(
            strings(page.prop("events"))
                .iter()
                .any(|event| event.starts_with("pricelist.")),
            sees,
            "{who}: events"
        );
        let actors: Vec<String> = page
            .prop("users")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|option| option["label"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(actors.contains(&"Rae Prices".to_owned()), sees, "{who}: actors");
    }

    // The export leaves them out the same way.
    for (user, sees) in [(&without, false), (&denied, false), (&with, true)] {
        let types = exported_record_types(user, &s.alpha).await?;
        let who = &user.name;
        assert_eq!(
            types.iter().any(|kind| kind == "Pricelist"),
            sees,
            "{who}: export pricelist"
        );
        assert_eq!(
            types.iter().any(|kind| kind == "Pricelist rule"),
            sees,
            "{who}: export rule"
        );
    }

    // Asking for them by filter gets nothing either.
    for url in [
        "/alpha/settings/audit?record_type=pricelist_item".to_owned(),
        "/alpha/settings/audit?event=pricelist.archived".to_owned(),
        format!("/alpha/settings/audit?user={}", rae.id),
    ] {
        let response = app.get(&url).acting_as(&without).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(
            page.prop("entries.data").and_then(Value::as_array).map(Vec::len),
            Some(0),
            "{url}"
        );
    }

    Ok(())
}

/// The Record type column of the Audit export as `user` would download it from `company`.
async fn exported_record_types(user: &User, company: &Company) -> laravel::Result<Vec<String>> {
    let filters: AuditFilters = serde_json::from_value(json!({})).expect("filters");
    let sheet = audit_exports::sheet(company, &filters, Visible::to(user, company).await?).await?;
    let column = sheet
        .columns
        .iter()
        .position(|column| column.header == "Record type")
        .expect("a Record type column");
    Ok(sheet
        .rows
        .iter()
        .filter_map(|row| match &row[column] {
            Cell::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect())
}

// ---------------------------------------------------------------------------------------------
// Used by
// ---------------------------------------------------------------------------------------------

fn names(companies: &[Company]) -> Vec<&str> {
    companies.iter().map(|company| company.name.as_str()).collect()
}

#[laravel::test]
async fn a_pricelist_is_used_by_the_companies_that_give_it_to_a_customer(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mut gamma = gamma().await?;
    let cora = customer(&s.alpha, "Cora Customer").await?;
    let dan = customer(&s.alpha, "Dan Customer").await?;
    let list = pricelist(&s.alpha, "PHP", vec![]).await?;
    let other = pricelist(&s.alpha, "PHP", vec![]).await?;

    // Nobody gives it to a customer yet; another company's terms alone don't count.
    crate::support::set_terms(&s.beta, &cora, Some(30), None).await?;
    set_customer_pricelist(&s.alpha, &dan, Some(&other)).await?;
    assert!(list.used_by_companies(s.alpha.id).await?.is_empty());

    set_customer_pricelist(&s.beta, &cora, Some(&list)).await?;
    set_customer_pricelist(&gamma, &cora, Some(&list)).await?;
    set_customer_pricelist(&gamma, &dan, Some(&list)).await?;
    assert_eq!(names(&list.used_by_companies(s.alpha.id).await?), ["Beta", "Gamma"]);
    // Never the company asking.
    assert_eq!(names(&list.used_by_companies(s.beta.id).await?), ["Gamma"]);
    assert_eq!(names(&other.used_by_companies(s.beta.id).await?), ["Alpha"]);

    // An inactive company doesn't count, nor one that took it away again.
    audit::transaction(async || update!(gamma { is_active: false }).await).await?;
    assert_eq!(names(&list.used_by_companies(s.alpha.id).await?), ["Beta"]);
    set_customer_pricelist(&s.beta, &cora, None).await?;
    assert!(list.used_by_companies(s.alpha.id).await?.is_empty());

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Routes and labels
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn stub_pricelist_routes_answer_404_until_their_slice_lands(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager"]).await?;
    let own = pricelist(&s.alpha, "PHP", vec![]).await?;
    let betas = pricelist(&s.beta, "PHP", vec![]).await?;
    let before = AuditLog::query().count().await?;

    for url in ["/alpha/pricelists", "/alpha/pricelists/create"] {
        app.get(url).acting_as(&s.alpha_user).await.assert_not_found();
    }
    app.post("/alpha/pricelists")
        .acting_as(&s.alpha_user)
        .json(json!({ "name": "Retail" }))
        .await
        .assert_not_found();
    // Alpha's own pricelist and one Beta owns, a shared record, both answer 404 for now.
    for id in [own.id, betas.id] {
        let url = format!("/alpha/pricelists/{id}");
        app.get(&url).acting_as(&s.alpha_user).await.assert_not_found();
        for (method, path) in [
            ("PUT", ""),
            ("DELETE", ""),
            ("POST", "/archive"),
            ("DELETE", "/archive"),
        ] {
            let url = format!("{url}{path}");
            let request = match method {
                "POST" => app.post(&url),
                "PUT" => app.put(&url),
                _ => app.delete(&url),
            };
            request
                .acting_as(&s.alpha_user)
                .json(json!({}))
                .await
                .assert_not_found();
        }
    }
    assert_eq!(AuditLog::query().count().await?, before);
    assert!(Pricelist::find_or_fail(own.id).await?.active);

    // Another company's URL never loads.
    assert_cannot_reach(&app, &s.alpha_user, "/beta/pricelists").await;
    assert_cannot_reach(&app, &s.alpha_user, &format!("/beta/pricelists/{}", betas.id)).await;

    Ok(())
}

#[test]
fn the_pricelist_types_and_events_are_labelled_shared_filters() {
    for (record_type, label) in [("pricelist", "Pricelist"), ("pricelist_item", "Pricelist rule")] {
        assert!(audit::RECORD_TYPES.contains(&record_type));
        assert!(audit::SHARED_RECORD_TYPES.contains(&record_type));
        assert_eq!(audit::record_type_label(record_type), label);
    }
    for (event, label) in [
        ("pricelist.archived", "Pricelist archived"),
        ("pricelist.restored", "Pricelist restored"),
    ] {
        assert!(audit::EVENTS.contains(&event));
        assert_eq!(audit::event_label(event), label);
    }
    // A company's choice of pricelist is its own setting, not shared.
    assert!(!audit::SHARED_RECORD_TYPES.contains(&CompanyPartner::RECORD_TYPE));
}

#[laravel::test]
async fn a_pricelist_is_in_use_while_any_contact_in_any_company_points_at_it(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let delta = create!(Company::factory() { name: "Delta", code: "delta" }).await?;
    let mut lapsed = customer(&s.alpha, "Lapsed Customer").await?;

    let unused = pricelist(&s.alpha, "PHP", vec![]).await?;
    assert!(!unused.is_in_use().await?);

    // This company's own customer.
    let own = pricelist(&s.alpha, "PHP", vec![]).await?;
    let cora = customer(&s.alpha, "Cora Customer").await?;
    set_customer_pricelist(&s.alpha, &cora, Some(&own)).await?;
    assert!(own.is_in_use().await?);
    assert!(own.used_by_companies(s.alpha.id).await?.is_empty());

    // An inactive company's customer: not "used by" for the confirm, but still in use.
    let inactive = pricelist(&s.alpha, "PHP", vec![]).await?;
    let mut delta_row = delta.clone();
    audit::transaction(async || update!(delta_row { is_active: false }).await).await?;
    set_customer_pricelist(&delta, &cora, Some(&inactive)).await?;
    assert!(inactive.is_in_use().await?);
    assert!(inactive.used_by_companies(s.alpha.id).await?.is_empty());

    // A contact that lost the customer role keeps the stored id.
    let lost = pricelist(&s.alpha, "PHP", vec![]).await?;
    set_customer_pricelist(&s.beta, &lapsed, Some(&lost)).await?;
    audit::transaction(async || {
        update!(lapsed {
            is_customer: false,
            is_supplier: true,
        })
        .await
    })
    .await?;
    assert!(lost.is_in_use().await?);
    assert_eq!(names(&lost.used_by_companies(s.alpha.id).await?), ["Beta"]);

    // Taking it away frees it again.
    set_customer_pricelist(&s.beta, &lapsed, None).await?;
    assert!(!lost.is_in_use().await?);

    Ok(())
}

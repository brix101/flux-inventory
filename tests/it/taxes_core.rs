//! Sprint 17 slice C1, taxes core: the taxes table's defaults and checks (rate 0 to 100, names
//! unique per company ignoring case, one default for sales and one for purchases per company),
//! the composite keys holding a product's default taxes and a PO line's tax to the company, the
//! migration's backfill keeping every PO's totals and approval amount, the History labels and the
//! Audit log, and the Settings → Taxes routes answering 404 until slice C2.

use crate::support::{
    assert_cannot_reach, entries, join, manager_of, member_in, po_line, po_lines, product, purchase_order,
    set_po_state, supplier, tax, two_companies,
};
use app::access::{self, Permission};
use app::approvals::Approvable;
use app::audit;
use app::models::{AuditLog, Company, CompanyProduct, Group, PoState, PurchaseOrder, PurchaseOrderLine, Tax, User};
use app::taxes::{self, TaxedLine};
use app::unique::explain_unique_violation;
use laravel::db;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

fn d(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn check_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_check_violation(&error))
}

fn key_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_foreign_key_violation(&error))
}

fn unique_violation<T>(result: laravel::Result<T>) -> bool {
    result.is_err_and(|error| db::is_unique_violation(&error))
}

/// The one field error a refused save gave, as `(field, message)`.
fn field_error<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("a validation error, got {error:?}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

/// A tax row written straight to the table, with these defaults set.
async fn raw_tax(company: &Company, name: &str, rate: &str, sales: bool, purchases: bool) -> laravel::Result<Tax> {
    let rate = d(rate);
    audit::transaction(async || {
        create!(Tax {
            company_id: company.id,
            name: name,
            rate: rate.clone(),
            default_sales: sales,
            default_purchases: purchases,
        })
        .await
    })
    .await
}

/// Creates a tax as a save would: checked first, then explained when the unique indexes refuse it.
async fn save_new(company: &Company, name: &str, sales: bool, purchases: bool) -> laravel::Result<Tax> {
    let saved = raw_tax(company, name, "12", sales, purchases).await;
    explain_unique_violation(saved, async || {
        Tax::ensure_unique(company.id, name, sales, purchases, None).await
    })
    .await
}

// ---------------------------------------------------------------------------------------------
// The taxes table
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn a_new_tax_is_active_excluded_and_no_default(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    assert_eq!(Tax::query().count().await?, 0, "new companies start with no taxes");

    let vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let fresh = Tax::find_or_fail(vat.id).await?;
    assert_eq!(fresh.company_id, s.alpha.id);
    assert_eq!(fresh.name, "VAT 12%");
    assert_eq!(fresh.rate.to_string(), "12.00");
    assert!(fresh.active);
    assert!(!fresh.included_in_price);
    assert!(!fresh.default_sales);
    assert!(!fresh.default_purchases);

    let included = tax(&s.alpha, "VAT 12% incl.", "12", true).await?;
    assert!(Tax::find_or_fail(included.id).await?.included_in_price);

    Ok(())
}

#[laravel::test]
async fn the_rate_stays_between_0_and_100(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    tax(&s.alpha, "Exempt", "0", false).await?;
    tax(&s.alpha, "Everything", "100", false).await?;
    tax(&s.alpha, "Half a cent", "0.01", false).await?;
    assert!(check_violation(tax(&s.alpha, "Too much", "100.01", false).await));
    assert!(check_violation(tax(&s.alpha, "Negative", "-0.01", false).await));
    assert!(check_violation(tax(&s.alpha, "Way too much", "250", false).await));

    // A blank name is refused; a name past 64 characters doesn't fit.
    assert!(check_violation(tax(&s.alpha, "   ", "12", false).await));
    assert!(tax(&s.alpha, &"V".repeat(65), "12", false).await.is_err());
    tax(&s.alpha, &"V".repeat(Tax::MAX_NAME), "12", false).await?;

    Ok(())
}

#[laravel::test]
async fn names_are_unique_in_a_company_ignoring_case(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let vat = tax(&s.alpha, "VAT 12%", "12", false).await?;

    assert!(unique_violation(tax(&s.alpha, "vat 12%", "10", false).await));
    // Another company may use the same name.
    tax(&s.beta, "VAT 12%", "12", false).await?;

    // A save that hits the index gets the field error the check gives.
    let (field, message) = field_error(save_new(&s.alpha, "Vat 12%", false, false).await);
    assert_eq!(field, "name");
    assert_eq!(message, "Another tax in this company already has this name.");
    // The tax itself, saved again under its own name, passes.
    Tax::ensure_unique(s.alpha.id, "vat 12%", false, false, Some(vat.id)).await?;
    // Beta's check looks at Beta's taxes only.
    Tax::ensure_unique(s.beta.id, "VAT 5%", false, false, None).await?;

    Ok(())
}

#[laravel::test]
async fn a_company_has_one_default_purchase_tax_and_one_default_sales_tax(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let vat = raw_tax(&s.alpha, "VAT 12%", "12", true, true).await?;

    // A second default for purchases (or sales) is refused; plain taxes aren't.
    assert!(unique_violation(raw_tax(&s.alpha, "VAT 5%", "5", false, true).await));
    assert!(unique_violation(raw_tax(&s.alpha, "VAT 5%", "5", true, false).await));
    raw_tax(&s.alpha, "VAT 5%", "5", false, false).await?;
    // Each company has its own.
    raw_tax(&s.beta, "VAT 12%", "12", true, true).await?;

    let (field, message) = field_error(save_new(&s.alpha, "Reduced", false, true).await);
    assert_eq!(
        (field.as_str(), message.as_str()),
        ("default_purchases", "Another tax is already the default for purchases.")
    );
    let (field, message) = field_error(save_new(&s.alpha, "Reduced", true, false).await);
    assert_eq!(
        (field.as_str(), message.as_str()),
        ("default_sales", "Another tax is already the default for sales.")
    );
    Tax::ensure_unique(s.alpha.id, "VAT 12%", true, true, Some(vat.id)).await?;

    // Moving the default: unset the old one first, then the new one may take it.
    let mut vat = vat;
    audit::transaction(async || {
        update!(vat {
            default_purchases: false
        })
        .await
    })
    .await?;
    raw_tax(&s.alpha, "VAT 7%", "7", false, true).await?;

    // An archived tax is never a default: archiving the default (still the sales one) is refused.
    let mut archived = vat;
    assert!(check_violation(
        audit::transaction(async || update!(archived { active: false }).await).await
    ));
    let mut seven = Tax::query()
        .filter(Tax::company_id.eq(s.alpha.id) & Tax::name.eq("VAT 7%"))
        .first_or_fail()
        .await?;
    assert!(check_violation(
        audit::transaction(async || update!(seven { active: false }).await).await
    ));
    let mut plain = Tax::query()
        .filter(Tax::company_id.eq(s.alpha.id) & Tax::name.eq("VAT 5%"))
        .first_or_fail()
        .await?;
    audit::transaction(async || update!(plain { active: false }).await).await?;
    assert!(check_violation(
        audit::transaction(async || update!(plain { default_sales: true }).await).await
    ));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Composite keys: a tax never crosses companies
// ---------------------------------------------------------------------------------------------

async fn product_settings(
    company: &Company,
    product_id: i64,
    sales_tax_id: Option<i64>,
    purchase_tax_id: Option<i64>,
) -> laravel::Result<CompanyProduct> {
    audit::transaction(async || {
        create!(CompanyProduct {
            company_id: company.id,
            product_id: product_id,
            unit_category_id: app::models::UnitCategory::COUNT,
            sales_tax_id: sales_tax_id,
            purchase_tax_id: purchase_tax_id,
        })
        .await
    })
    .await
}

/// Sets or clears the line's tax with its copied rate and flag. Reloads the row first: `update!`
/// writes only what differs from the instance, so a stale copy could skip clearing the tax.
async fn set_line_tax(line: &PurchaseOrderLine, tax: Option<&Tax>) -> laravel::Result<()> {
    let mut line = PurchaseOrderLine::find_or_fail(line.id).await?;
    let (id, rate, included) = match tax {
        Some(tax) => (Some(tax.id), Some(tax.rate.clone()), Some(tax.included_in_price)),
        None => (None, None, None),
    };
    audit::transaction(async || {
        update!(line {
            tax_id: id,
            tax_rate: rate.clone(),
            tax_included: included,
        })
        .await
    })
    .await
}

#[laravel::test]
async fn a_products_default_taxes_are_this_companys(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let alpha_vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let beta_vat = tax(&s.beta, "VAT 12%", "12", false).await?;

    assert!(key_violation(
        product_settings(&s.alpha, bolt.id, Some(beta_vat.id), None).await
    ));
    assert!(key_violation(
        product_settings(&s.alpha, bolt.id, None, Some(beta_vat.id)).await
    ));
    let settings = product_settings(&s.alpha, bolt.id, Some(alpha_vat.id), Some(alpha_vat.id)).await?;
    assert_eq!(settings.sales_tax_id, Some(alpha_vat.id));
    assert_eq!(settings.purchase_tax_id, Some(alpha_vat.id));
    // Beta's own row may use Beta's tax on the same shared product.
    product_settings(&s.beta, bolt.id, Some(beta_vat.id), Some(beta_vat.id)).await?;
    // No taxes is fine.
    product_settings(&s.alpha, nut.id, None, None).await?;

    // A tax a product uses can't be deleted.
    let used = Tax::find_or_fail(alpha_vat.id).await?;
    assert!(key_violation(audit::transaction(async || used.delete().await).await));
    let unused = tax(&s.alpha, "Unused", "1", false).await?;
    audit::transaction(async || unused.delete().await).await?;

    Ok(())
}

#[laravel::test]
async fn a_po_lines_tax_is_this_companys_with_its_copied_rate(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let order = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&bolt, "10", "12")]).await?;
    let line = po_lines(&order).await?.remove(0);
    let alpha_vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let beta_vat = tax(&s.beta, "VAT 12%", "12", false).await?;

    // A line from before taxes carries none.
    assert_eq!(
        (line.tax_id, line.tax_rate.clone(), line.tax_included),
        (None, None, None)
    );

    assert!(key_violation(set_line_tax(&line, Some(&beta_vat)).await));
    set_line_tax(&line, Some(&alpha_vat)).await?;
    let fresh = PurchaseOrderLine::find_or_fail(line.id).await?;
    assert_eq!(fresh.tax_id, Some(alpha_vat.id));
    assert_eq!(fresh.tax_rate.map(|rate| rate.to_string()).as_deref(), Some("12.00"));
    assert_eq!(fresh.tax_included, Some(false));
    set_line_tax(&line, None).await?;
    let cleared = PurchaseOrderLine::find_or_fail(line.id).await?;
    assert_eq!(
        (cleared.tax_id, cleared.tax_rate, cleared.tax_included),
        (None, None, None)
    );

    // The copied rate and flag come with the tax, never without it.
    let mut half = PurchaseOrderLine::find_or_fail(line.id).await?;
    assert!(check_violation(
        audit::transaction(async || update!(half {
            tax_id: Some(alpha_vat.id)
        })
        .await)
        .await
    ));
    let mut stray = PurchaseOrderLine::find_or_fail(line.id).await?;
    assert!(check_violation(
        audit::transaction(async || update!(stray {
            tax_rate: Some(d("12"))
        })
        .await)
        .await
    ));
    let mut over = PurchaseOrderLine::find_or_fail(line.id).await?;
    assert!(check_violation(
        audit::transaction(async || {
            update!(over {
                tax_id: Some(alpha_vat.id),
                tax_rate: Some(d("100.01")),
                tax_included: Some(false),
            })
            .await
        })
        .await
    ));

    // A tax on a line can't be deleted.
    set_line_tax(&line, Some(&alpha_vat)).await?;
    let used = Tax::find_or_fail(alpha_vat.id).await?;
    assert!(key_violation(audit::transaction(async || used.delete().await).await));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The migration's backfill
// ---------------------------------------------------------------------------------------------

/// What a PO and its lines read before and after the backfill: the PO's totals, approval amount
/// and `updated_at`, and each line's total.
async fn snapshot(order: &PurchaseOrder) -> laravel::Result<(Vec<String>, Vec<String>)> {
    let order = PurchaseOrder::find_or_fail(order.id).await?;
    let totals = vec![
        order.untaxed_total.to_string(),
        order.total.to_string(),
        order.amount().await?.to_string(),
        order.updated_at.to_string(),
    ];
    let lines = po_lines(&order)
        .await?
        .iter()
        .map(|line| format!("{} {}", line.line_total, line.updated_at))
        .collect();
    Ok((totals, lines))
}

#[laravel::test]
async fn the_backfill_keeps_every_pos_totals_and_approval_amount(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    // Lines that round: 3 × 0.3333 = 1.00 and 0.5 × 0.67 = 0.34 (0.335 half up).
    let draft = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "3", "0.3333"), po_line(&nut, "0.5", "0.67")],
    )
    .await?;
    let approved = purchase_order(
        &s.beta,
        &acme,
        &s.beta_user,
        vec![po_line(&bolt, "44700", "1"), po_line(&nut, "0.5", "0.67")],
    )
    .await?;
    let approved = set_po_state(&approved, PoState::Approved).await?;
    let orders = [&draft, &approved];

    // Existing rows, as before the migration filled the new columns.
    db::query!("update purchase_order_lines set line_untaxed = 0, line_tax = 3")
        .statement()
        .await?;
    db::query!("update purchase_orders set tax_total = 9")
        .statement()
        .await?;
    let mut before = Vec::new();
    for order in orders {
        before.push(snapshot(order).await?);
    }
    let history_before = AuditLog::query().count().await?;

    let mut tx = db::begin().await?;
    taxes::backfill_purchase_orders(&mut tx).await?;
    tx.commit().await?;

    for (order, before) in orders.into_iter().zip(before) {
        assert_eq!(snapshot(order).await?, before, "{} keeps its totals", order.number);
        let fresh = PurchaseOrder::find_or_fail(order.id).await?;
        assert_eq!(fresh.tax_total.to_string(), "0.00");
        let lines = po_lines(order).await?;
        for line in &lines {
            assert_eq!(line.line_untaxed, line.line_total);
            assert_eq!(line.line_untaxed.to_string(), line.line_total.to_string());
            assert_eq!(line.line_tax.to_string(), "0.00");
            assert_eq!(line.tax_id, None);
        }
        // `taxes::totals` on the untaxed lines gives the saved totals, as `purchasing::totals` did.
        let taxed: Vec<TaxedLine> = lines
            .iter()
            .map(|line| TaxedLine {
                quantity: line.quantity.clone(),
                unit_price: line.unit_price.clone(),
                tax: None,
            })
            .collect();
        let totals = taxes::totals(&taxed);
        assert_eq!(totals.untaxed, fresh.untaxed_total);
        assert_eq!(totals.total, fresh.total);
        assert_eq!(totals.tax, fresh.tax_total);
    }
    assert_eq!(snapshot(&draft).await?.0[..3], ["1.34", "1.34", "1.34"]);
    assert_eq!(snapshot(&approved).await?.0[..3], ["44700.34", "44700.34", "44700.34"]);
    assert_eq!(
        AuditLog::query().count().await?,
        history_before,
        "the backfill writes no history"
    );

    // Running it again changes nothing.
    let after = snapshot(&draft).await?;
    let mut tx = db::begin().await?;
    taxes::backfill_purchase_orders(&mut tx).await?;
    tx.commit().await?;
    assert_eq!(snapshot(&draft).await?, after);

    Ok(())
}

#[laravel::test]
async fn running_the_backfill_again_leaves_taxed_pos_alone(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let nut = product(&s.alpha, "Hex nut M8", "NUT-M8").await?;
    let vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let order = purchase_order(
        &s.alpha,
        &acme,
        &s.alpha_user,
        vec![po_line(&bolt, "1", "100"), po_line(&nut, "1", "10")],
    )
    .await?;
    let untaxed = purchase_order(&s.alpha, &acme, &s.alpha_user, vec![po_line(&nut, "1", "10")]).await?;
    // The first line taxed as C4 will save it: 100.00 + 12.00 = 112.00, the PO 122.00 with 12.00 tax.
    let taxed_line = po_lines(&order).await?.remove(0);
    set_line_tax(&taxed_line, Some(&vat)).await?;
    let (order_id, line_id) = (order.id, taxed_line.id);
    db::query!(
        "update purchase_order_lines set line_untaxed = 100, line_tax = 12, line_total = 112 where id = {line_id}"
    )
    .statement()
    .await?;
    db::query!("update purchase_orders set tax_total = 12, untaxed_total = 110, total = 122 where id = {order_id}")
        .statement()
        .await?;

    let mut tx = db::begin().await?;
    taxes::backfill_purchase_orders(&mut tx).await?;
    tx.commit().await?;

    let fresh = PurchaseOrder::find_or_fail(order.id).await?;
    assert_eq!(fresh.tax_total.to_string(), "12.00", "a taxed PO keeps its tax total");
    assert_eq!(fresh.total.to_string(), "122.00");
    let lines = po_lines(&order).await?;
    let amounts: Vec<[String; 3]> = lines
        .iter()
        .map(|line| [&line.line_untaxed, &line.line_tax, &line.line_total].map(ToString::to_string))
        .collect();
    assert_eq!(
        amounts,
        [
            ["100.00".to_owned(), "12.00".to_owned(), "112.00".to_owned()],
            ["10.00".to_owned(), "0.00".to_owned(), "10.00".to_owned()],
        ]
    );
    // A PO with no taxed line still gets 0.
    assert_eq!(
        PurchaseOrder::find_or_fail(untaxed.id).await?.tax_total.to_string(),
        "0.00"
    );

    Ok(())
}

/// A buyer (Purchase: User) in Alpha.
async fn buyer(company: &Company) -> laravel::Result<User> {
    member_in(company, "Bo Buyer", "bo@taxes.test", &["purchase_user"]).await
}

fn assert_untaxed(lines: &[PurchaseOrderLine]) {
    for line in lines {
        assert_eq!(line.line_untaxed, line.line_total, "line {}", line.id);
        assert_eq!(line.line_untaxed.to_string(), line.line_total.to_string());
        assert_eq!(line.line_tax.to_string(), "0.00");
        assert_eq!(line.tax_id, None);
    }
}

#[laravel::test]
async fn a_po_line_saved_through_the_page_is_untaxed_until_taxes_reach_pos(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let buyer = buyer(&s.alpha).await?;
    let acme = supplier(&s.alpha, "Acme Supply").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let line = |quantity: &str, unit_price: &str| {
        json!({
            "id": null,
            "product_id": bolt.id,
            "description": bolt.name,
            "quantity": quantity,
            "unit_id": bolt.purchase_unit_id,
            "unit_price": unit_price,
        })
    };

    app.post("/alpha/purchase-orders")
        .acting_as(&buyer)
        .json(json!({
            "supplier_id": acme.id,
            "expected_date": null,
            "notes": null,
            "lines": [line("3", "0.3333"), line("1", "0.335")],
        }))
        .await
        .assert_redirect();
    let order = PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(s.alpha.id))
        .first_or_fail()
        .await?;
    let lines = po_lines(&order).await?;
    let totals: Vec<String> = lines.iter().map(|line| line.line_untaxed.to_string()).collect();
    assert_eq!(totals, ["1.00", "0.34"]);
    assert_untaxed(&lines);
    assert_eq!(order.tax_total.to_string(), "0.00");

    // Saving again changes an existing line and adds one: every line stays untaxed.
    let kept = json!({
        "id": lines[0].id,
        "product_id": bolt.id,
        "description": bolt.name,
        "quantity": "7",
        "unit_id": bolt.purchase_unit_id,
        "unit_price": "2.5",
    });
    app.put(format!("/alpha/purchase-orders/{}", order.id))
        .acting_as(&buyer)
        .json(json!({
            "supplier_id": acme.id,
            "expected_date": null,
            "notes": null,
            "lines": [kept, line("2", "1.005")],
        }))
        .await
        .assert_redirect();
    let lines = po_lines(&order).await?;
    let totals: Vec<String> = lines.iter().map(|line| line.line_untaxed.to_string()).collect();
    assert_eq!(totals, ["17.50", "2.01"]);
    assert_untaxed(&lines);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// History and the Audit log
// ---------------------------------------------------------------------------------------------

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

#[test]
fn tax_is_a_labelled_record_type_of_the_company() {
    assert!(audit::RECORD_TYPES.contains(&Tax::RECORD_TYPE));
    assert_eq!(audit::record_type_label("tax"), "Tax");
    assert!(!audit::SHARED_RECORD_TYPES.contains(&"tax"), "taxes are per company");
}

#[laravel::test]
async fn tax_changes_are_logged_with_their_labels(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    audit::act_as(&s.alpha_user);

    let vat = tax(&s.alpha, "VAT 12%", "12", true).await?;
    let logs = entries("tax", vat.id).await?;
    assert_eq!(logs.len(), 1);
    let log = &logs[0];
    assert_eq!(log.event, "created");
    assert_eq!(log.company_id, Some(s.alpha.id));
    assert_eq!(log.record_label, "VAT 12%");
    assert_eq!(log.user_name, s.alpha_user.name);
    // The first entry lists what was set, not the defaults.
    assert_eq!(
        changes_of(log),
        [
            change("Name", None, Some("VAT 12%")),
            change("Rate", None, Some("12%")),
            change("Included in price", None, Some("Yes")),
        ]
    );

    let mut vat = vat;
    audit::transaction(async || {
        update!(vat {
            name: "VAT 10%",
            rate: d("10"),
            included_in_price: false,
            default_sales: true,
            default_purchases: true,
        })
        .await
    })
    .await?;
    let log = entries("tax", vat.id).await?.pop().expect("an entry");
    assert_eq!(log.event, "updated");
    assert_eq!(
        changes_of(&log),
        [
            change("Name", Some("VAT 12%"), Some("VAT 10%")),
            change("Rate", Some("12%"), Some("10%")),
            change("Included in price", Some("Yes"), Some("No")),
            change("Default for sales", Some("No"), Some("Yes")),
            change("Default for purchases", Some("No"), Some("Yes")),
        ]
    );

    let mut vat = vat;
    audit::transaction(async || update!(vat { rate: d("12.5") }).await).await?;
    let log = entries("tax", vat.id).await?.pop().expect("an entry");
    assert_eq!(changes_of(&log), [change("Rate", Some("10%"), Some("12.5%"))]);

    // Archiving: a default first stops being one.
    let mut vat = vat;
    audit::transaction(async || {
        update!(vat {
            active: false,
            default_sales: false,
            default_purchases: false,
        })
        .await
    })
    .await?;
    let log = entries("tax", vat.id).await?.pop().expect("an entry");
    assert_eq!(
        changes_of(&log),
        [
            change("Active", Some("Yes"), Some("No")),
            change("Default for sales", Some("Yes"), Some("No")),
            change("Default for purchases", Some("Yes"), Some("No")),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_products_default_taxes_are_logged_by_name(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "BOLT-M8").await?;
    let vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let exempt = tax(&s.alpha, "VAT exempt", "0", false).await?;

    let mut settings = product_settings(&s.alpha, bolt.id, None, Some(vat.id)).await?;
    let log = entries("product_settings", settings.id).await?.pop().expect("an entry");
    assert_eq!(log.subject_type, "product");
    assert_eq!(log.subject_id, bolt.id);
    assert_eq!(changes_of(&log), [change("Purchase tax", None, Some("VAT 12%"))]);

    audit::transaction(async || {
        update!(settings {
            sales_tax_id: Some(exempt.id),
            purchase_tax_id: None,
        })
        .await
    })
    .await?;
    let log = entries("product_settings", settings.id).await?.pop().expect("an entry");
    assert_eq!(
        changes_of(&log),
        [
            change("Sales tax", None, Some("VAT exempt")),
            change("Purchase tax", Some("VAT 12%"), None),
        ]
    );

    Ok(())
}

/// A member of `company` whose only group is a custom one holding `audit:view` alone.
async fn audit_reader(company: &Company) -> laravel::Result<User> {
    let user = create!(User::factory() { name: "Aldo Auditor", email: "aldo@taxes.test" }).await?;
    join(company, &user).await?;
    audit::transaction(async || {
        let readers = create!(Group {
            company_id: company.id,
            name: "Audit readers",
        })
        .await?;
        access::set_group_permissions(&readers, &[Permission::AuditView]).await?;
        access::add_to_group(&readers, &user).await
    })
    .await?;
    Ok(user)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

#[laravel::test]
async fn the_audit_log_shows_tax_entries_to_anyone_who_reads_it(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let reader = audit_reader(&s.alpha).await?;
    let vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    tax(&s.beta, "Beta VAT", "12", false).await?;

    let response = app
        .get("/alpha/settings/audit?record_type=tax")
        .acting_as(&reader)
        .await;
    let page = response.assert_ok().assert_inertia();
    let rows = page
        .prop("entries.data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let labels: Vec<&str> = rows.iter().filter_map(|row| row["recordLabel"].as_str()).collect();
    assert_eq!(labels, ["VAT 12%"], "Alpha's tax only, never Beta's");
    assert_eq!(rows[0]["recordType"], json!("tax"));
    assert!(strings(page.prop("recordTypes")).contains(&"tax".to_owned()));

    // Beta's tax never shows in Alpha's log, nor Alpha's in Beta's.
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::record_type.eq("tax") & AuditLog::record_id.eq(vat.id))
            .filter(AuditLog::company_id.eq(s.beta.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn the_tax_routes_answer_404_until_their_slice(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let admin = manager_of(&s.alpha, "Ada Admin", "ada@taxes.test").await?;
    let alpha_vat = tax(&s.alpha, "VAT 12%", "12", false).await?;
    let beta_vat = tax(&s.beta, "VAT 12%", "12", false).await?;

    for url in [
        "/alpha/settings/taxes".to_owned(),
        "/alpha/settings/taxes/create".to_owned(),
        format!("/alpha/settings/taxes/{}", alpha_vat.id),
    ] {
        app.get(url).acting_as(&admin).await.assert_not_found();
    }
    app.post("/alpha/settings/taxes")
        .acting_as(&admin)
        .json(json!({ "name": "VAT 5%", "rate": "5" }))
        .await
        .assert_not_found();
    app.put(format!("/alpha/settings/taxes/{}", alpha_vat.id))
        .acting_as(&admin)
        .json(json!({ "name": "VAT 5%", "rate": "5" }))
        .await
        .assert_not_found();
    assert_eq!(Tax::query().count().await?, 2, "nothing saved");

    // Another company's tax never binds through this company's URL, and another company's URLs
    // never load.
    assert_cannot_reach(&app, &admin, &format!("/alpha/settings/taxes/{}", beta_vat.id)).await;
    assert_cannot_reach(&app, &admin, "/beta/settings/taxes").await;

    Ok(())
}

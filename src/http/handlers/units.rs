use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::col;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::list::{GroupCount, group_key, headers, page_size};
use crate::models::{
    Company, CompanyPolicy, CompanyProduct, Product, PurchaseOrderLine, RequisitionLine, SupplierPrice, Unit,
    UnitCategory, User,
};
use crate::unique::explain_unique_violation;

#[laravel::input]
#[validate(authenticated)]
pub struct UnitForm {
    #[validate(required, max_length(50))]
    name: String,
    #[validate(required, exists(UnitCategory::id))]
    unit_category_id: i64,
    #[validate(required, decimal(0, 6), min_value(0), max_value(99999999))]
    factor: Decimal,
}

#[laravel::query]
#[derive(Serialize)]
pub struct UnitFilters {
    #[validate(max_length(50))]
    search: Option<String>,
    category: Option<i64>,
    #[validate(one_of("unit_category"))]
    group_by: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

/// A unit as the pages show it (`UnitOption` in `types/catalog.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitRow {
    id: i64,
    name: String,
    unit_category_id: i64,
    unit_category_name: String,
    factor: String,
    is_reference: bool,
    /// The unit category's id when the list is grouped by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    group_key: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitCategoryOption {
    id: i64,
    name: String,
    reference_unit: String,
}

pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<UnitFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;

    let categories = unit_categories().await?;
    let filtered = Unit::query()
        .when_some(filters.search.as_deref(), |q, term| q.filter(Unit::name.contains(term)))
        .when_some(filters.category, |q, id| q.filter(Unit::unit_category_id.eq(id)));
    // Already ordered by unit category, so grouping only adds the headers.
    let page = filtered
        .clone()
        .with(Unit::unit_category)
        .order_by(Unit::unit_category_id)
        .order_by(Unit::is_reference.desc())
        .order_by(Unit::factor)
        .order_by(Unit::name)
        .order_by(Unit::id)
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);

    let grouped = filters.group_by.is_some();
    let groups = if grouped {
        let counts: Vec<GroupCount<i64>> = filtered
            .select_column(Unit::unit_category_id)
            .select((
                Unit::unit_category_id.expr().alias("key"),
                col("*").count().alias("count"),
            ))
            .group_by([Unit::unit_category_id])
            .get()
            .await?;
        let counts: HashMap<String, i64> = counts
            .into_iter()
            .map(|row| (group_key(Some(row.key)), row.count))
            .collect();
        let page_keys = page.items().iter().map(|unit| group_key(Some(unit.unit_category_id)));
        headers(page_keys, &counts, |key| {
            let id = key.parse::<i64>().ok();
            categories
                .iter()
                .find(|category| Some(category.id) == id)
                .map(|category| category.name.clone())
                .unwrap_or_default()
        })
    } else {
        Vec::new()
    };

    let units = page
        .appends(&filters)
        .with_path(format!("/{}/units", company.code))
        .map(|unit| UnitRow {
            group_key: grouped.then(|| group_key(Some(unit.unit_category_id))),
            ..row(&unit)
        });

    Ok(inertia::render(
        "units/Index",
        props! {
            "company" => company,
            "units" => units,
            "groups" => groups,
            "filters" => filters,
            "unitCategories" => categories,
        },
    ))
}

pub async fn create(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;

    Ok(inertia::render(
        "units/Form",
        props! {
            "company" => company,
            "unit" => None::<UnitRow>,
            "inUse" => false,
            "unitCategories" => unit_categories().await?,
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<UnitForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;
    ensure_valid_factor(&form.factor)?;
    ensure_unique_name(&form, None).await?;

    let saved = audit::transaction(async || {
        create!(Unit {
            unit_category_id: form.unit_category_id,
            name: &form.name,
            factor: form.factor.clone(),
        })
        .await
    })
    .await;
    let unit = explain_unique_violation(saved, async || ensure_unique_name(&form, None).await).await?;

    inertia::flash("toast", format!("Unit {} created.", unit.name))?;

    Ok(Redirect::to(format!("/{}/units/{}", company.code, unit.id)))
}

pub async fn edit(user: Authenticated<User>, company: Company, unit: Unit) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;

    let mut unit = unit;
    unit.load(Unit::unit_category).await?;
    let in_use = is_in_use(unit.id).await?;
    let (company_id, unit_id) = (company.id, unit.id);

    Ok(inertia::render(
        "units/Form",
        props! {
            "history" => inertia::defer(async move || audit::history(company_id, "unit", unit_id).await).rescue(),
            "company" => company,
            "unit" => Some(row(&unit)),
            "inUse" => in_use,
            "unitCategories" => unit_categories().await?,
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    unit: Unit,
    Valid(form): Valid<UnitForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;
    if unit.is_reference {
        invalid!(unit => "Reference units can't be changed.");
    }
    ensure_valid_factor(&form.factor)?;
    ensure_meaning_kept(&unit, &form).await?;
    let unit_id = unit.id;
    ensure_unique_name(&form, Some(unit_id)).await?;

    let saved = audit::transaction(async || {
        // A supplier price or PO line saved meanwhile may have started using it.
        let mut unit = lock_unit(unit_id).await?;
        ensure_meaning_kept(&unit, &form).await?;
        update!(unit {
            unit_category_id: form.unit_category_id,
            name: &form.name,
            factor: form.factor.clone(),
        })
        .await?;
        Ok(unit)
    })
    .await;
    let unit = explain_unique_violation(saved, async || ensure_unique_name(&form, Some(unit_id)).await).await?;

    inertia::flash("toast", format!("Unit {} saved.", unit.name))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, unit: Unit) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;
    if unit.is_reference {
        invalid!(unit => "Reference units can't be deleted.");
    }
    ensure_not_in_use(unit.id).await?;

    let name = unit.name.clone();
    audit::transaction(async || {
        let unit = lock_unit(unit.id).await?;
        ensure_not_in_use(unit.id).await?;
        unit.delete().await
    })
    .await?;

    inertia::flash("toast", format!("Unit {name} deleted."))?;

    Ok(Redirect::to(format!("/{}/units", company.code)))
}

fn row(unit: &Unit) -> UnitRow {
    UnitRow {
        id: unit.id,
        name: unit.name.clone(),
        unit_category_id: unit.unit_category_id,
        unit_category_name: unit.unit_category.name.clone(),
        factor: unit.factor.normalized().to_string(),
        is_reference: unit.is_reference,
        group_key: None,
    }
}

async fn unit_categories() -> laravel::Result<Vec<UnitCategoryOption>> {
    let references = Unit::query().filter(Unit::is_reference.eq(true)).get().await?;
    let categories = UnitCategory::query().order_by(UnitCategory::id).get().await?;

    Ok(categories
        .into_iter()
        .map(|category| UnitCategoryOption {
            reference_unit: references
                .iter()
                .find(|unit| unit.unit_category_id == category.id)
                .map(|unit| unit.name.clone())
                .unwrap_or_default(),
            id: category.id,
            name: category.name,
        })
        .collect())
}

/// Locks the unit `FOR UPDATE`, so a supplier price or PO line naming it (they lock it `FOR SHARE`)
/// either commits first and shows in [`is_in_use`], or waits and then sees the change.
async fn lock_unit(unit_id: i64) -> laravel::Result<Unit> {
    Unit::query()
        .filter(Unit::id.eq(unit_id))
        .lock_for_update()
        .first_or_fail()
        .await
}

async fn ensure_meaning_kept(unit: &Unit, form: &UnitForm) -> laravel::Result<()> {
    let changes_meaning = form.factor != unit.factor || form.unit_category_id != unit.unit_category_id;
    if changes_meaning && is_in_use(unit.id).await? {
        invalid!(factor => "Products use this unit, so its factor and category can't change. Make a new unit instead.");
    }
    Ok(())
}

async fn ensure_not_in_use(unit_id: i64) -> laravel::Result<()> {
    if is_in_use(unit_id).await? {
        invalid!(unit => "Products use this unit, so it can't be deleted.");
    }
    Ok(())
}

/// A unit is in use once a product, a company's product settings, a supplier price, a PO line or
/// a requisition line point at it.
async fn is_in_use(unit_id: i64) -> laravel::Result<bool> {
    let on_products = Product::query()
        .filter(Product::stock_unit_id.eq(unit_id) | Product::purchase_unit_id.eq(unit_id))
        .exists()
        .await?;
    if on_products {
        return Ok(true);
    }
    let in_settings = CompanyProduct::query()
        .filter(CompanyProduct::purchase_unit_id.eq(unit_id))
        .exists()
        .await?;
    if in_settings {
        return Ok(true);
    }
    // PO lines keep their unit's factor, but the unit's name and category still describe them.
    let on_supplier_prices = SupplierPrice::query()
        .filter(SupplierPrice::unit_id.eq(unit_id))
        .exists()
        .await?;
    if on_supplier_prices {
        return Ok(true);
    }
    let on_po_lines = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::unit_id.eq(unit_id))
        .exists()
        .await?;
    if on_po_lines {
        return Ok(true);
    }
    RequisitionLine::query()
        .filter(RequisitionLine::unit_id.eq(unit_id))
        .exists()
        .await
}

fn ensure_valid_factor(factor: &Decimal) -> laravel::Result<()> {
    if factor.is_zero() {
        invalid!(factor => "The factor must be above 0.");
    }
    Ok(())
}

/// Names are unique across the catalog, ignoring case; the unique index is the last guard.
async fn ensure_unique_name(form: &UnitForm, except: Option<i64>) -> laravel::Result<()> {
    let name = form.name.as_str();
    let taken = Unit::query()
        .filter(laravel::db::raw!("lower(name) = lower({name})"))
        .filter(Unit::id.ne(except.unwrap_or(0)))
        .exists()
        .await?;
    if taken {
        invalid!(name => "Another unit already has this name.");
    }
    Ok(())
}

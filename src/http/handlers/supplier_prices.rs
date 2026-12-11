//! A product's supplier prices (the product page's Purchase tab): shared by every company, owned by
//! the company that added them (a label only a super admin changes). Add, Edit and Remove each
//! save on their own, with `suppliers:edit` and `products:view` in the current company.

use std::collections::{BTreeMap, HashMap};

use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{ValidRequest, ValidatesRequest, invalid};
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::models::{
    Company, CompanyName, CompanyPartner, CompanyPolicy, Partner, Product, SupplierPrice, Unit, UnitCategory, User,
};
use crate::unique::explain_unique_violation;

/// Its own form name keeps its errors apart from the product forms on the same page.
#[laravel::input]
#[validate(form = "supplier_price")]
pub struct SupplierPriceForm {
    #[validate(required, label = "supplier")]
    supplier_id: i64,
    #[validate(max_length(64), label = "supplier code")]
    supplier_code: Option<String>,
    /// Empty: the product's purchase unit.
    #[validate(label = "unit")]
    unit_id: Option<i64>,
    /// Per `unit_id`, in `currency`.
    #[validate(required, decimal(0, 4), min_value(0), max_value(9999999999))]
    price: Decimal,
    #[transform(uppercase)]
    #[validate(required)]
    currency: String,
    /// A hint only: below it the price still fills in.
    #[validate(decimal(0, 3), max_value(99999999999), label = "minimum quantity")]
    min_quantity: Option<Decimal>,
    #[validate(min_value(0), max_value(365), label = "lead time")]
    lead_time_days: Option<i32>,
}

/// Saving a price needs `suppliers:edit` and `products:view` (the toast names the product), refused
/// before the form is read.
impl ValidatesRequest for SupplierPriceForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        may_edit(&user, &company).await
    }
}

async fn may_edit(user: &User, company: &Company) -> laravel::Result<bool> {
    Ok(user
        .can(CompanyPolicy::allows, (company, &Permission::SuppliersEdit))
        .await?
        && user
            .can(CompanyPolicy::allows, (company, &Permission::ProductsView))
            .await?)
}

/// The owner select, read only from a super admin: from anyone else the field is never decoded.
#[laravel::input]
#[validate(authenticated, form = "supplier_price")]
pub struct OwnerChange {
    #[validate(label = "owner")]
    owner_company_id: Option<i64>,
}

/// A row of the Purchase tab (`SupplierPriceRow` in `types/purchasing.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SupplierPriceRow {
    id: i64,
    supplier: SupplierName,
    supplier_code: Option<String>,
    unit_id: i64,
    unit_name: String,
    /// 4 decimals, in `currency`.
    price: String,
    currency: String,
    /// 3 decimals, in the unit.
    min_quantity: Option<String>,
    lead_time_days: Option<i32>,
    owner_company: CompanyName,
    /// The other active companies with a PO line for this product from this supplier: Save first
    /// asks "Beta also buys this. Change it for every company?".
    used_by: Vec<CompanyName>,
}

#[derive(Serialize)]
struct SupplierName {
    id: i64,
    name: String,
}

#[derive(db::FromRow)]
struct Ordering {
    supplier_id: i64,
    company_id: i64,
}

/// The product's supplier prices, by supplier name, then currency.
pub(crate) async fn rows(company: &Company, product: &Product) -> laravel::Result<Vec<SupplierPriceRow>> {
    let prices = SupplierPrice::query()
        .filter(SupplierPrice::product_id.eq(product.id))
        .get()
        .await?;
    if prices.is_empty() {
        return Ok(Vec::new());
    }
    let suppliers: HashMap<i64, String> =
        Partner::find_many(prices.iter().map(|price| price.supplier_id).collect::<Vec<_>>())
            .await?
            .into_iter()
            .map(|partner| (partner.id, partner.name))
            .collect();
    let units: HashMap<i64, String> = Unit::find_many(prices.iter().map(|price| price.unit_id).collect::<Vec<_>>())
        .await?
        .into_iter()
        .map(|unit| (unit.id, unit.name))
        .collect();
    let companies: HashMap<i64, Company> = Company::query()
        .get()
        .await?
        .into_iter()
        .map(|company| (company.id, company))
        .collect();
    let (product_id, company_id) = (product.id, company.id);
    let orderings = db::query!(
        "SELECT DISTINCT po.supplier_id, l.company_id FROM purchase_order_lines l \
         JOIN purchase_orders po ON po.company_id = l.company_id AND po.id = l.purchase_order_id \
         WHERE l.product_id = {product_id} AND l.company_id <> {company_id} AND po.state <> 'cancelled'"
    )
    .select_as::<Ordering>()
    .await?;
    let mut used_by: BTreeMap<i64, Vec<&Company>> = BTreeMap::new();
    for ordering in orderings {
        if let Some(other) = companies.get(&ordering.company_id).filter(|other| other.is_active) {
            used_by.entry(ordering.supplier_id).or_default().push(other);
        }
    }
    let company_name = |id: i64| {
        companies.get(&id).map_or_else(
            || CompanyName {
                id,
                name: format!("#{id}"),
            },
            |company| company.clone().into(),
        )
    };

    let mut rows: Vec<SupplierPriceRow> = prices
        .into_iter()
        .map(|price| {
            let mut buyers: Vec<CompanyName> = used_by
                .get(&price.supplier_id)
                .into_iter()
                .flatten()
                .map(|other| (*other).clone().into())
                .collect();
            buyers.sort_by(|a, b| a.name.cmp(&b.name));
            SupplierPriceRow {
                id: price.id,
                supplier: SupplierName {
                    id: price.supplier_id,
                    name: suppliers.get(&price.supplier_id).cloned().unwrap_or_default(),
                },
                supplier_code: price.supplier_code,
                unit_id: price.unit_id,
                unit_name: units.get(&price.unit_id).cloned().unwrap_or_default(),
                price: price.price.with_scale(4).to_string(),
                currency: price.currency,
                min_quantity: price.min_quantity.map(|quantity| quantity.with_scale(3).to_string()),
                lead_time_days: price.lead_time_days,
                owner_company: company_name(price.owner_company_id),
                used_by: buyers,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        (a.supplier.name.to_lowercase(), &a.currency, a.id).cmp(&(b.supplier.name.to_lowercase(), &b.currency, b.id))
    });
    Ok(rows)
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    Valid(form): Valid<SupplierPriceForm>,
) -> laravel::Result<Redirect> {
    ensure_may_edit(&user, &company).await?;
    let supplier = offered_supplier(&company, form.supplier_id).await?;
    let values = Values::check(&form, &product).await?;

    let saved = audit::transaction(async || {
        let product = lock_product(product.id).await?;
        lock_partner(supplier.id).await?;
        offered_supplier(&company, supplier.id).await?;
        lock_unit_of(values.unit_id, &product).await?;
        ensure_unique(&supplier, product.id, &values.currency, None).await?;
        create!(SupplierPrice {
            supplier_id: supplier.id,
            product_id: product.id,
            unit_category_id: product.unit_category_id,
            owner_company_id: company.id,
            supplier_code: values.supplier_code.as_deref(),
            unit_id: values.unit_id,
            price: values.price.clone(),
            currency: values.currency.as_str(),
            min_quantity: values.min_quantity.clone(),
            lead_time_days: values.lead_time_days,
        })
        .await
    })
    .await;
    explain_unique_violation(saved, async || {
        ensure_unique(&supplier, product.id, &values.currency, None).await
    })
    .await?;

    inertia::flash("toast", format!("{} price for {} added.", supplier.name, product.name))?;

    Ok(Redirect::back())
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    supplier_price: SupplierPrice,
    input: ValidRequest<SupplierPriceForm>,
) -> laravel::Result<Redirect> {
    ensure_may_edit(&user, &company).await?;
    ensure_of_product(&supplier_price, &product)?;
    let requested_owner = requested_owner(&user, &supplier_price, input.request()).await?;
    let (form, _) = input.into_parts();
    // A supplier archived or hidden here since stays on its price; switching to one isn't allowed.
    let supplier = if form.supplier_id == supplier_price.supplier_id {
        Partner::find_or_fail(form.supplier_id).await?
    } else {
        offered_supplier(&company, form.supplier_id).await?
    };
    let values = Values::check(&form, &product).await?;

    let saved = audit::transaction(async || {
        let product = lock_product(product.id).await?;
        lock_partner(supplier.id).await?;
        // Every price save locks the product first, so the price's supplier read now is current.
        let current_supplier_id = SupplierPrice::find_or_fail(supplier_price.id).await?.supplier_id;
        if supplier.id != current_supplier_id {
            offered_supplier(&company, supplier.id).await?;
        }
        lock_unit_of(values.unit_id, &product).await?;
        let mut price = SupplierPrice::query()
            .filter(SupplierPrice::id.eq(supplier_price.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        ensure_unique(&supplier, product.id, &values.currency, Some(price.id)).await?;
        let owner_company_id = requested_owner.unwrap_or(price.owner_company_id);
        update!(price {
            supplier_id: supplier.id,
            supplier_code: values.supplier_code.as_deref(),
            unit_id: values.unit_id,
            price: values.price.clone(),
            currency: values.currency.as_str(),
            min_quantity: values.min_quantity.clone(),
            lead_time_days: values.lead_time_days,
            owner_company_id: owner_company_id,
        })
        .await?;
        Ok(price)
    })
    .await;
    explain_unique_violation(saved, async || {
        ensure_unique(&supplier, product.id, &values.currency, Some(supplier_price.id)).await
    })
    .await?;

    inertia::flash("toast", format!("{} price for {} saved.", supplier.name, product.name))?;

    Ok(Redirect::back())
}

/// Removes the price for every company; PO lines keep their own copies.
pub async fn destroy(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    supplier_price: SupplierPrice,
) -> laravel::Result<Redirect> {
    ensure_may_edit(&user, &company).await?;
    ensure_of_product(&supplier_price, &product)?;
    let supplier = Partner::find_or_fail(supplier_price.supplier_id).await?;

    audit::transaction(async || {
        lock_product(product.id).await?;
        let price = SupplierPrice::query()
            .filter(SupplierPrice::id.eq(supplier_price.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        price.delete().await
    })
    .await?;

    inertia::flash(
        "toast",
        format!("{} price for {} removed.", supplier.name, product.name),
    )?;

    Ok(Redirect::back())
}

/// The checked values of the form, the unit defaulting to the product's purchase unit.
struct Values {
    supplier_code: Option<String>,
    unit_id: i64,
    price: Decimal,
    currency: String,
    min_quantity: Option<Decimal>,
    lead_time_days: Option<i32>,
}

impl Values {
    async fn check(form: &SupplierPriceForm, product: &Product) -> laravel::Result<Self> {
        let unit_id = form.unit_id.unwrap_or(product.purchase_unit_id);
        ensure_unit_of(Unit::find(unit_id).await?, product).await?;
        if !CURRENCIES.contains(&form.currency.as_str()) {
            invalid!(currency => "Enter a three-letter currency code, such as PHP or USD.");
        }
        if form
            .min_quantity
            .as_ref()
            .is_some_and(|quantity| quantity.is_zero() || *quantity < Decimal::default())
        {
            invalid!(min_quantity => "The minimum quantity must be more than 0, or left empty.");
        }
        Ok(Values {
            supplier_code: form.supplier_code.clone(),
            unit_id,
            price: form.price.clone(),
            currency: form.currency.clone(),
            min_quantity: form.min_quantity.clone(),
            lead_time_days: form.lead_time_days,
        })
    }
}

async fn ensure_may_edit(user: &User, company: &Company) -> laravel::Result<()> {
    user.authorize(CompanyPolicy::allows, (company, &Permission::SuppliersEdit))
        .await?;
    user.authorize(CompanyPolicy::allows, (company, &Permission::ProductsView))
        .await
}

/// The unit must be of the product's category.
async fn ensure_unit_of(unit: Option<Unit>, product: &Product) -> laravel::Result<()> {
    if !unit.is_some_and(|unit| unit.unit_category_id == product.unit_category_id) {
        let category = UnitCategory::find_or_fail(product.unit_category_id).await?;
        invalid!(unit_id => format!("Pick a unit of {}.", category.name.to_lowercase()));
    }
    Ok(())
}

/// Locks the unit `FOR SHARE`, so it can't change category or be deleted before the price commits
/// (`units::update` and `units::destroy` lock it `FOR UPDATE` and then check it isn't in use).
async fn lock_unit_of(unit_id: i64, product: &Product) -> laravel::Result<()> {
    let unit = Unit::query().filter(Unit::id.eq(unit_id)).shared_lock().first().await?;
    ensure_unit_of(unit, product).await
}

/// Locks the supplier `FOR SHARE`, so it can't be archived or lose the Supplier role before the
/// price commits; hiding it here locks it `FOR UPDATE` too (`CompanyPartner::locked_for`).
async fn lock_partner(partner_id: i64) -> laravel::Result<()> {
    Partner::query()
        .filter(Partner::id.eq(partner_id))
        .shared_lock()
        .first_or_fail()
        .await?;
    Ok(())
}

/// A supplier a new price may name: a contact with the Supplier role, active and not hidden here.
async fn offered_supplier(company: &Company, supplier_id: i64) -> laravel::Result<Partner> {
    let partner = Partner::find(supplier_id).await?;
    let hidden_here = CompanyPartner::for_company(company.id, supplier_id)
        .await?
        .is_some_and(|settings| !settings.active);
    match partner {
        Some(partner) if partner.is_supplier && partner.active && !hidden_here => Ok(partner),
        _ => invalid!(supplier_id => "Pick an active supplier."),
    }
}

/// One price per supplier, product and currency.
async fn ensure_unique(
    supplier: &Partner,
    product_id: i64,
    currency: &str,
    except: Option<i64>,
) -> laravel::Result<()> {
    let taken = SupplierPrice::query()
        .filter(
            SupplierPrice::supplier_id.eq(supplier.id)
                & SupplierPrice::product_id.eq(product_id)
                & SupplierPrice::currency.eq(currency),
        )
        .when_some(except, |query, id| query.filter(SupplierPrice::id.ne(id)))
        .exists()
        .await?;
    if taken {
        invalid!(currency => format!("{} already has a {currency} price for this product.", supplier.name));
    }
    Ok(())
}

/// Two saves of the product's prices run one after the other, so the second sees the first's row.
/// `FOR NO KEY UPDATE`: unlike `FOR UPDATE` it doesn't block the `FOR KEY SHARE` lock that rows
/// referencing the product take for their foreign key checks. Returns the product as locked.
/// Lock order in a price save: product, supplier, unit, then the price row.
async fn lock_product(product_id: i64) -> laravel::Result<Product> {
    db::query!("select id from products where id = {product_id} for no key update")
        .scalar::<i64>()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    Product::find_or_fail(product_id).await
}

/// The routes skip scoped bindings (the product is shared), so the price's product is checked here.
fn ensure_of_product(price: &SupplierPrice, product: &Product) -> laravel::Result<()> {
    if price.product_id != product.id {
        return Err(laravel::abort(404));
    }
    Ok(())
}

/// The owner a super admin asked for, or `None` to keep the current one. Only an active company.
async fn requested_owner(user: &User, price: &SupplierPrice, request: &Request) -> laravel::Result<Option<i64>> {
    if !user.is_super_admin {
        return Ok(None);
    }
    let change: OwnerChange = request.validate().await?;
    match change.owner_company_id {
        Some(id) if id != price.owner_company_id => {
            if !Company::find(id).await?.is_some_and(|company| company.is_active) {
                invalid!(owner_company_id => "Pick an active company.");
            }
            Ok(Some(id))
        }
        _ => Ok(None),
    }
}

/// ISO 4217 codes in use (2026): a supplier's price keeps its own currency, never converted.
const CURRENCIES: &[&str] = &[
    "AED", "AFN", "ALL", "AMD", "ANG", "AOA", "ARS", "AUD", "AWG", "AZN", "BAM", "BBD", "BDT", "BGN", "BHD", "BIF",
    "BMD", "BND", "BOB", "BRL", "BSD", "BTN", "BWP", "BYN", "BZD", "CAD", "CDF", "CHF", "CLP", "CNY", "COP", "CRC",
    "CUP", "CVE", "CZK", "DJF", "DKK", "DOP", "DZD", "EGP", "ERN", "ETB", "EUR", "FJD", "FKP", "GBP", "GEL", "GHS",
    "GIP", "GMD", "GNF", "GTQ", "GYD", "HKD", "HNL", "HTG", "HUF", "IDR", "ILS", "INR", "IQD", "IRR", "ISK", "JMD",
    "JOD", "JPY", "KES", "KGS", "KHR", "KMF", "KPW", "KRW", "KWD", "KYD", "KZT", "LAK", "LBP", "LKR", "LRD", "LSL",
    "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT", "MOP", "MRU", "MUR", "MVR", "MWK", "MXN", "MYR", "MZN", "NAD",
    "NGN", "NIO", "NOK", "NPR", "NZD", "OMR", "PAB", "PEN", "PGK", "PHP", "PKR", "PLN", "PYG", "QAR", "RON", "RSD",
    "RUB", "RWF", "SAR", "SBD", "SCR", "SDG", "SEK", "SGD", "SHP", "SLE", "SOS", "SRD", "SSP", "STN", "SVC", "SYP",
    "SZL", "THB", "TJS", "TMT", "TND", "TOP", "TRY", "TTD", "TWD", "TZS", "UAH", "UGX", "USD", "UYU", "UZS", "VES",
    "VND", "VUV", "WST", "XAF", "XCD", "XCG", "XOF", "XPF", "YER", "ZAR", "ZMW", "ZWG",
];

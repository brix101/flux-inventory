use laravel::db::{self, Condition, Value};
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::audit::{Audited, Format, ModelEvent, Record, current_company_id};
use crate::models::category::category_path;
use crate::models::{Category, Company, Tax, Unit, UnitCategory};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ProductType {
    /// Has stock and moves.
    Stocked,
    /// Delivery, labour: goes on POs and quotations but never touches stock.
    Service,
}

impl ProductType {
    pub const ALL: [ProductType; 2] = [ProductType::Stocked, ProductType::Service];

    pub fn label(self) -> &'static str {
        match self {
            ProductType::Stocked => "Stocked",
            ProductType::Service => "Service",
        }
    }

    /// The stored and serialized value ("stocked"), also the list's Group by key.
    pub fn key(self) -> &'static str {
        match self {
            ProductType::Stocked => "stocked",
            ProductType::Service => "service",
        }
    }

    pub fn from_key(key: &str) -> Option<ProductType> {
        ProductType::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

/// One SKU in the catalog every company shares. Each company's price override, cost and reorder
/// level live in [`CompanyProduct`].
///
/// `scope_bindings` scopes a child through any relationship between the two models, a lone
/// `#[belongs_to]` on the child included. So `Company` has no relationship to products, and the
/// product routes call `without_scoped_bindings()`: through `owner_company` they would 404 a
/// product another company owns.
#[model]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub barcode: Option<String>,
    pub category_id: Option<i64>,
    pub product_type: ProductType,
    pub unit_category_id: i64,
    pub stock_unit_id: i64,
    pub purchase_unit_id: i64,
    pub description: Option<String>,
    #[default]
    pub active: bool,
    /// The company it was created in: a label ("Owned by Beta Supply") that grants nothing. Only
    /// a super admin changes it.
    pub owner_company_id: i64,
    /// The shared sale price per stock unit, used in companies whose currency is
    /// [`Product::price_currency`]; never converted.
    pub sale_price: Option<Decimal>,
    /// The currency of the company that saved the shared price; set whenever the price is.
    pub price_currency: Option<String>,
    /// The main image shown now: its folder under [`Product::image_folder`]. Not tracked: the
    /// upload writes `product.image_changed` itself.
    pub image_version: Option<String>,
    /// An upload the optimizer job is still working on; it becomes `image_version` once both
    /// sizes are written.
    pub image_pending_version: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub category: BelongsTo<Option<Category>>,
    #[belongs_to]
    pub unit_category: BelongsTo<UnitCategory>,
    #[belongs_to]
    pub stock_unit: BelongsTo<Unit>,
    #[belongs_to]
    pub purchase_unit: BelongsTo<Unit>,
    #[belongs_to]
    pub owner_company: BelongsTo<Company>,
    #[has_many]
    pub company_settings: HasMany<CompanyProduct>,
}

/// The sizes a product image is served in: each fits inside a square box of that many pixels.
/// Also the `{size}` route parameter, so any other size is a 404.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum ImageSize {
    /// List rows.
    #[serde(rename = "96")]
    Small,
    /// The product page.
    #[serde(rename = "512")]
    Large,
}

impl ImageSize {
    pub const ALL: [ImageSize; 2] = [ImageSize::Small, ImageSize::Large];

    pub fn pixels(self) -> u32 {
        match self {
            ImageSize::Small => 96,
            ImageSize::Large => 512,
        }
    }

    /// The optimized file's name in a version folder, "96.webp".
    pub fn file_name(self) -> String {
        format!("{}.webp", self.pixels())
    }
}

/// Where the price used in a company comes from (`priceSource` in `types/catalog.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceSource {
    /// The company's own sale price here.
    Company,
    /// The shared price, in the company's currency.
    Shared,
}

impl Product {
    /// The shared sale price's label in history entries.
    pub const SHARED_SALE_PRICE: &'static str = "Sale price (all companies)";

    /// The folder of one uploaded image on the private disk: its original while the job runs,
    /// then its optimized sizes. No company in the path: images are shared.
    pub fn image_folder(product_id: i64, version: &str) -> String {
        format!("{}/{version}", Product::images_folder(product_id))
    }

    /// The folder holding all of a product's image versions.
    pub fn images_folder(product_id: i64) -> String {
        format!("products/{product_id}")
    }

    /// The image's URL in a company, `/alpha/products/7/image/96?v=..`, or none when it has no
    /// image yet. The version in the URL lets the browser cache it for good.
    pub fn image_url(&self, code: &str, size: ImageSize) -> Option<String> {
        let version = self.image_version.as_deref()?;
        Some(format!(
            "/{code}/products/{}/image/{}?v={version}",
            self.id,
            size.pixels()
        ))
    }

    /// A condition on `products`: the company hid the product (its `company_products` row is
    /// inactive). Negate it for the products shown there.
    pub fn hidden_in(company_id: i64) -> Condition {
        db::raw!(
            "exists (select 1 from company_products cp where cp.product_id = products.id \
             and cp.company_id = {company_id} and not cp.active)"
        )
        .into()
    }

    /// The price a company uses: its own price here, else the shared price when it's in the
    /// company's currency, else none. `settings` is the company's row for this product.
    pub fn price_used(&self, settings: Option<&CompanyProduct>, currency: &str) -> Option<(Decimal, PriceSource)> {
        match settings.and_then(|row| row.sale_price.clone()) {
            Some(price) => Some((price, PriceSource::Company)),
            None => self
                .sale_price
                .clone()
                .filter(|_| self.price_currency.as_deref() == Some(currency))
                .map(|price| (price, PriceSource::Shared)),
        }
    }
}

impl Audited for Product {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("sku", "SKU"),
        ("barcode", "Barcode"),
        ("category_id", "Category"),
        ("product_type", "Type"),
        ("stock_unit_id", "Stock unit"),
        ("purchase_unit_id", "Purchase unit"),
        ("sale_price", Product::SHARED_SALE_PRICE),
        ("description", "Description"),
        ("active", "Active"),
        ("owner_company_id", "Owner"),
    ];

    const SHOWN_WITH: &'static [(&'static str, &'static str)] = &[("sale_price", "price_currency")];

    /// The shared price with its currency, "PHP 12.50": the same amount in another currency is a
    /// different price.
    fn shown_with(_column: &'static str, value: Value<'static>, with: &Value<'static>) -> Value<'static> {
        match (&value, with) {
            (Value::Decimal(Some(amount)), Value::Text(Some(currency))) => {
                Value::Text(Some(format!("{currency} {}", money_text(amount)).into()))
            }
            _ => value,
        }
    }

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("product", self.id, &self.name, current_company_id()).owned_by(self.owner_company_id))
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Updated, ["active"]) if self.active => Some("product.restored"),
            (ModelEvent::Updated, ["active"]) => Some("product.archived"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "category_id" => category_path(value, format).await,
            "stock_unit_id" | "purchase_unit_id" => unit_name(value, format).await,
            "owner_company_id" => Company::display_name(value, format).await,
            // A price logged without its currency (the saved row didn't carry it) reads like the others.
            "sale_price" => Ok(match value {
                Value::Decimal(Some(amount)) => Some(money_text(amount)),
                _ => format.readable(value),
            }),
            "product_type" => Ok(format.readable(value).map(|key| match key.as_str() {
                "stocked" => ProductType::Stocked.label().to_owned(),
                "service" => ProductType::Service.label().to_owned(),
                _ => key,
            })),
            _ => Ok(format.readable(value)),
        }
    }
}

async fn unit_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
    let Some(id) = format.readable(value).and_then(|id| id.parse::<i64>().ok()) else {
        return Ok(None);
    };
    Ok(Some(
        Unit::query()
            .filter(Unit::id.eq(id))
            .first()
            .await?
            .map_or_else(|| format!("#{id}"), |unit| unit.name),
    ))
}

#[factory(Product)]
pub struct ProductFactory;

impl ProductFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Product> {
        let number = fake.unique().number(1..=999_999);
        create!(Product {
            name: format!("{} {number}", fake.word()),
            sku: format!("SKU-{number:06}"),
            product_type: ProductType::Stocked,
            // A short code: the company factory's slug sometimes passes the 32 characters a code may have.
            owner_company: Company::factory()
                .state(|company, fake| company.code(format!("owner-{}", fake.unique().number(1..=999_999_999)))),
            unit_category_id: UnitCategory::COUNT,
            stock_unit_id: Unit::PCS,
            purchase_unit_id: Unit::PCS,
        })
    }

    pub fn service(self) -> Self {
        self.state(|product, _| product.product_type(ProductType::Service))
    }
}

/// A company's own settings for a shared product. A company with no row uses the defaults
/// (shown, cost 0, no price); the row is created the first time the company changes one.
#[model]
pub struct CompanyProduct {
    pub id: i64,
    pub company_id: i64,
    pub product_id: i64,
    /// The product's unit category: the database holds the purchase unit to it.
    pub unit_category_id: i64,
    #[default]
    pub active: bool,
    /// Per stock unit.
    #[default]
    pub average_cost: Decimal,
    /// Per stock unit; empty until set.
    pub sale_price: Option<Decimal>,
    /// In the stock unit.
    pub reorder_level: Option<Decimal>,
    /// When different from the product's default purchase unit.
    pub purchase_unit_id: Option<i64>,
    /// This company's default tax on the product's sales lines (Sprint 17): one of its own taxes.
    pub sales_tax_id: Option<i64>,
    /// This company's default tax on the product's PO lines (Sprint 17): one of its own taxes.
    pub purchase_tax_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to]
    pub purchase_unit: BelongsTo<Option<Unit>>,
}

impl CompanyProduct {
    /// The average cost's label in history entries.
    pub const AVERAGE_COST: &'static str = "Average cost";

    /// The company's settings row for the product, if it has changed any setting yet.
    pub async fn for_company(company_id: i64, product_id: i64) -> laravel::Result<Option<CompanyProduct>> {
        CompanyProduct::query()
            .filter(CompanyProduct::company_id.eq(company_id) & CompanyProduct::product_id.eq(product_id))
            .first()
            .await
    }

    /// Like [`CompanyProduct::for_company`], after locking the product row until the transaction
    /// ends, so two saves of the company's settings run one after the other and the second sees
    /// the row the first created. Call it inside `audit::transaction`.
    pub async fn locked_for(company_id: i64, product_id: i64) -> laravel::Result<Option<CompanyProduct>> {
        Product::query()
            .filter(Product::id.eq(product_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        CompanyProduct::for_company(company_id, product_id).await
    }
}

impl Audited for CompanyProduct {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("active", "Active"),
        ("average_cost", CompanyProduct::AVERAGE_COST),
        ("sale_price", "Sale price here"),
        ("reorder_level", "Reorder level"),
        ("purchase_unit_id", "Purchase unit (this company)"),
        ("sales_tax_id", "Sales tax"),
        ("purchase_tax_id", "Purchase tax"),
    ];

    /// The row only exists because a setting changed, so its first save reads as a change.
    const CREATED_AS_CHANGE: bool = true;

    async fn audit_record(&self) -> laravel::Result<Record> {
        let product = Product::query().filter(Product::id.eq(self.product_id)).first().await?;
        let label = product.map_or_else(|| format!("#{}", self.product_id), |product| product.name);
        Ok(Record::new("product_settings", self.id, label, Some(self.company_id)).on("product", self.product_id))
    }

    /// The first save lists what was set, not the defaults the row started from.
    fn logged_on_create(column: &'static str, value: &Value<'static>) -> bool {
        match (column, value) {
            ("active", Value::Boolean(Some(active))) => !active,
            ("average_cost", Value::Decimal(Some(cost))) => !cost.is_zero(),
            _ => true,
        }
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Created | ModelEvent::Updated, ["active"]) if self.active => Some("product.shown"),
            (ModelEvent::Created | ModelEvent::Updated, ["active"]) => Some("product.hidden"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("purchase_unit_id", _) => unit_name(value, format).await,
            ("sales_tax_id" | "purchase_tax_id", _) => Tax::display_name(value, format).await,
            ("average_cost" | "sale_price", Value::Decimal(Some(amount))) => Ok(Some(money_text(amount))),
            ("reorder_level", Value::Decimal(Some(quantity))) => Ok(Some(quantity.normalized().to_string())),
            _ => Ok(format.readable(value)),
        }
    }
}

/// A price or cost as people read it, whatever scale it was saved with: at least 2 decimals,
/// more only when they matter ("12.50", "0.1235").
fn money_text(amount: &Decimal) -> String {
    let amount = amount.normalized();
    if amount.fractional_digit_count() < 2 {
        amount.with_scale(2).to_string()
    } else {
        amount.to_string()
    }
}

#[factory(CompanyProduct)]
pub struct CompanyProductFactory;

impl CompanyProductFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<CompanyProduct> {
        create!(CompanyProduct {
            company: Company::factory(),
            product: Product::factory(),
            unit_category_id: UnitCategory::COUNT,
        })
    }

    /// Settings for this product, in its unit category.
    pub fn for_product(self, product: &Product) -> Self {
        let unit_category_id = product.unit_category_id;
        self.for_(CompanyProduct::product, product)
            .state(move |row, _| row.unit_category_id(unit_category_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_size_is_its_route_parameter() {
        for size in ImageSize::ALL {
            let parsed: ImageSize = serde_json::from_value(size.pixels().to_string().into()).unwrap();
            assert_eq!(parsed, size);
        }
        assert!(serde_json::from_value::<ImageSize>("300".into()).is_err());
    }

    #[test]
    fn a_product_type_key_is_its_serialized_value() {
        for kind in ProductType::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.key());
            assert_eq!(ProductType::from_key(kind.key()), Some(kind));
        }
        assert_eq!(ProductType::from_key("Service"), None);
    }
}

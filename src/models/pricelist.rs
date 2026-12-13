use laravel::db::Value;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::audit::{Audited, Format, ModelEvent, Record, current_company_id};
use crate::models::purchasing;
use crate::models::{Company, CompanyPartner, Product};
use crate::money;

/// A list of sale prices every company shares, like Odoo's pricelists (Sprint 17): rules that give
/// a product, or every product, a fixed price or a discount. It keeps the creating company's
/// currency for good and applies only where a company's currency matches (never converted). Each
/// company gives it to a customer in [`CompanyPartner::pricelist_id`].
///
/// Like products and contacts, `Company` has no relationship to pricelists and the record routes
/// call `without_scoped_bindings()`: scoped through `owner_company`, every company but the owner
/// would get a 404.
#[model]
pub struct Pricelist {
    pub id: i64,
    /// Up to [`Pricelist::MAX_NAME`] characters.
    pub name: String,
    /// The creating company's, never changed.
    pub currency: String,
    #[default]
    pub active: bool,
    /// The company it was created in: a label ("Owned by Beta Supply") that grants nothing. Only
    /// a super admin changes it.
    pub owner_company_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub owner_company: BelongsTo<Company>,
    #[has_many]
    pub items: HasMany<PricelistItem>,
}

impl Pricelist {
    /// Its record type in the audit log: shared, on its page in every company, and hidden without
    /// `pricelists:view`.
    pub const RECORD_TYPE: &'static str = "pricelist";

    /// The longest name, in characters.
    pub const MAX_NAME: usize = 64;

    /// The most rules a pricelist may have, checked on save.
    pub const MAX_ITEMS: usize = 500;

    /// The other active companies, by name, that use it: for the "also uses this pricelist"
    /// confirm only, never for Delete (that is [`Pricelist::is_in_use`]). Each id source adds its
    /// companies here, as the product page joins its own: those that give it to a customer
    /// ([`Pricelist::customer_company_ids`]), and quotations from Sprint 19. A contact that lost the
    /// customer role or is hidden here still counts, because the stored id is kept.
    pub async fn used_by_companies(&self, except: i64) -> laravel::Result<Vec<Company>> {
        let ids = Pricelist::customer_company_ids(self.id, except).await?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        Company::query()
            .filter(Company::id.is_in(ids) & Company::is_active.eq(true))
            .order_by(Company::name)
            .get()
            .await
    }

    /// The ids of the companies, other than `except`, that give the pricelist to a contact
    /// (`company_partners.pricelist_id`), whatever the contact's role or Hide here.
    pub async fn customer_company_ids(pricelist_id: i64, except: i64) -> laravel::Result<Vec<i64>> {
        CompanyPartner::query()
            .filter(CompanyPartner::pricelist_id.eq(pricelist_id) & CompanyPartner::company_id.ne(except))
            .pluck(CompanyPartner::company_id)
            .await
    }

    /// Whether anything points at it, in any company (inactive ones, hidden contacts and contacts
    /// that lost the customer role included, because the stored id is kept): Delete refuses it,
    /// checked under the pricelist lock so the database's restrict key never turns into a 500.
    /// Quotations add to this in Sprint 19.
    pub async fn is_in_use(&self) -> laravel::Result<bool> {
        CompanyPartner::query()
            .filter(CompanyPartner::pricelist_id.eq(self.id))
            .exists()
            .await
    }

    /// A pricelist id from a history entry, as the pricelist's name ("#7" once it's gone): how a
    /// customer's pricelist reads ("Pricelist: — → Wholesale").
    pub async fn display_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        let Some(id) = format.readable(value).and_then(|id| id.parse::<i64>().ok()) else {
            return Ok(None);
        };
        Ok(Some(
            Pricelist::query()
                .filter(Pricelist::id.eq(id))
                .first()
                .await?
                .map_or_else(|| format!("#{id}"), |pricelist| pricelist.name),
        ))
    }
}

impl Audited for Pricelist {
    /// The currency never changes: only the first save lists it.
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("currency", "Currency"),
        ("active", "Active"),
        ("owner_company_id", "Owner"),
    ];

    /// Logged in the company it was edited from, listed in the owner's Audit log too.
    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(
            Record::new(Pricelist::RECORD_TYPE, self.id, &self.name, current_company_id())
                .owned_by(self.owner_company_id),
        )
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Updated, ["active"]) if self.active => Some("pricelist.restored"),
            (ModelEvent::Updated, ["active"]) => Some("pricelist.archived"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "owner_company_id" => Company::display_name(value, format).await,
            _ => Ok(format.readable(value)),
        }
    }
}

#[factory(Pricelist)]
pub struct PricelistFactory;

impl PricelistFactory {
    /// An active pricelist in PHP with a numbered name, owned by a new company.
    fn definition(fake: &mut Faker) -> impl IntoCreate<Pricelist> {
        let number = fake.unique().number(1..=999_999);
        create!(Pricelist {
            name: format!("Pricelist {number}"),
            currency: "PHP",
            // A short code: the company factory's slug sometimes passes the 32 characters a code may have.
            owner_company: Company::factory()
                .state(|company, fake| company.code(format!("owner-{}", fake.unique().number(1..=999_999_999)))),
        })
    }
}

/// What a pricelist rule gives: a fixed price per stock unit, or a percentage off the price used
/// in the company. The database holds exactly the matching column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PricelistItemKind {
    Fixed,
    Discount,
}

impl PricelistItemKind {
    /// The stored and serialized value ("fixed").
    pub fn key(self) -> &'static str {
        match self {
            PricelistItemKind::Fixed => "fixed",
            PricelistItemKind::Discount => "discount",
        }
    }
}

/// One rule of a pricelist: for a product, or All products without one, from a minimum quantity in
/// the product's stock unit, optionally between two dates (both inclusive), a fixed price or a
/// discount. Its history shows on the pricelist's.
#[model]
pub struct PricelistItem {
    pub id: i64,
    pub pricelist_id: i64,
    /// Empty means All products.
    pub product_id: Option<i64>,
    /// 3 decimals, at least 0, in the product's stock unit.
    #[default]
    pub min_quantity: Decimal,
    pub kind: PricelistItemKind,
    /// Per stock unit, 4 decimals, in the pricelist's currency: set only for [`PricelistItemKind::Fixed`].
    pub fixed_price: Option<Decimal>,
    /// A percentage, 0 to 100, 2 decimals: set only for [`PricelistItemKind::Discount`].
    pub discount: Option<Decimal>,
    pub valid_from: Option<Date>,
    pub valid_to: Option<Date>,
    /// The order the rules show in, from 0.
    pub position: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub pricelist: BelongsTo<Pricelist>,
    #[belongs_to(foreign_key = "product_id")]
    pub product: BelongsTo<Option<Product>>,
}

impl PricelistItem {
    /// Its record type in the audit log, shown in its pricelist's History.
    pub const RECORD_TYPE: &'static str = "pricelist_item";

    /// How a rule without a product reads, in History and on the page.
    pub const ALL_PRODUCTS: &'static str = "All products";
}

impl Audited for PricelistItem {
    /// The kind shows through which of the price and the discount is set.
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("product_id", "Product"),
        ("min_quantity", "Minimum quantity"),
        ("fixed_price", "Fixed price"),
        ("discount", "Discount"),
        ("valid_from", "Valid from"),
        ("valid_to", "Valid to"),
    ];

    /// The first save leaves out a minimum quantity of 0: it means no minimum.
    fn logged_on_create(column: &'static str, value: &Value<'static>) -> bool {
        match (column, value) {
            ("min_quantity", Value::Decimal(Some(quantity))) => !quantity.is_zero(),
            _ => true,
        }
    }

    /// Named after its product ("Hex bolt M8", or "All products"), in its pricelist's History, and
    /// listed in the pricelist owner's Audit log like the pricelist.
    async fn audit_record(&self) -> laravel::Result<Record> {
        let label = match self.product_id {
            Some(id) => Product::query()
                .filter(Product::id.eq(id))
                .first()
                .await?
                .map_or_else(|| format!("#{id}"), |product| product.name),
            None => PricelistItem::ALL_PRODUCTS.to_owned(),
        };
        let record = Record::new(PricelistItem::RECORD_TYPE, self.id, label, current_company_id())
            .on(Pricelist::RECORD_TYPE, self.pricelist_id);
        let owner = Pricelist::query()
            .filter(Pricelist::id.eq(self.pricelist_id))
            .first()
            .await?
            .map(|pricelist| pricelist.owner_company_id);
        Ok(match owner {
            Some(owner) => record.owned_by(owner),
            None => record,
        })
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("product_id", _) => purchasing::product_name(value, format).await,
            ("fixed_price", Value::Decimal(Some(price))) => Ok(Some(money::price_text(price))),
            ("discount", Value::Decimal(Some(discount))) => Ok(Some(format!("{}%", discount.normalized()))),
            ("min_quantity", Value::Decimal(Some(quantity))) => Ok(Some(quantity.normalized().to_string())),
            _ => Ok(format.readable(value)),
        }
    }

    /// A rule without a product is for All products.
    fn display_empty(column: &'static str) -> Option<&'static str> {
        match column {
            "product_id" => Some(PricelistItem::ALL_PRODUCTS),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_kind_key_is_its_serialized_value() {
        for kind in [PricelistItemKind::Fixed, PricelistItemKind::Discount] {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.key());
        }
    }
}

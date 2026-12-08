use laravel::db::Value;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::validation::invalid;

use crate::audit::{Audited, Format, Record, current_company_id};
use crate::money::round_half_up;

/// Count, Weight, Volume or Length. Created by the migration and never edited.
#[model]
pub struct UnitCategory {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub units: HasMany<Unit>,
}

impl UnitCategory {
    pub const COUNT: i64 = 1;
    pub const WEIGHT: i64 = 2;
    pub const VOLUME: i64 = 3;
    pub const LENGTH: i64 = 4;
}

/// A unit of measure, shared by every company: `factor` of its category's reference unit
/// (Box of 100 = 100 pcs, g = 0.001 kg).
#[model]
pub struct Unit {
    pub id: i64,
    pub unit_category_id: i64,
    pub name: String,
    pub factor: Decimal,
    #[default]
    pub is_reference: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub unit_category: BelongsTo<UnitCategory>,
}

impl Unit {
    /// The reference units the migration creates.
    pub const PCS: i64 = 1;
    pub const KG: i64 = 2;
    pub const LITRE: i64 = 3;
    pub const METRE: i64 = 4;

    /// A quantity in `unit` as a quantity in the product's `stock_unit`, rounded half up to 3
    /// decimals: 5 × Box of 100 is 500 pcs. Refused when the units are in different categories or
    /// the result rounds to 0.
    pub fn to_stock(quantity: &Decimal, unit: &Unit, stock_unit: &Unit) -> laravel::Result<Decimal> {
        Unit::ensure_same_category(unit, stock_unit)?;
        let converted = round_half_up(&(quantity * &unit.factor / &stock_unit.factor), 3);
        if converted.is_zero() {
            invalid!(quantity => format!("That is less than 0.001 {}.", stock_unit.name));
        }
        Ok(converted)
    }

    /// A price per `unit` as a cost per `stock_unit`, rounded half up to 4 decimals: 250.00 a Box
    /// of 100 is 2.5000 a pcs.
    pub fn price_to_stock(price: &Decimal, unit: &Unit, stock_unit: &Unit) -> laravel::Result<Decimal> {
        Unit::ensure_same_category(unit, stock_unit)?;
        Ok(round_half_up(&(price * &stock_unit.factor / &unit.factor), 4))
    }

    fn ensure_same_category(unit: &Unit, stock_unit: &Unit) -> laravel::Result<()> {
        if unit.unit_category_id != stock_unit.unit_category_id {
            invalid!(unit_id => format!("Pick a unit in the same category as {}.", stock_unit.name));
        }
        Ok(())
    }
}

impl Audited for Unit {
    const TRACKED: &'static [(&'static str, &'static str)] =
        &[("name", "Name"), ("unit_category_id", "Category"), ("factor", "Factor")];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("unit", self.id, &self.name, current_company_id()))
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("unit_category_id", _) => match format.readable(value).and_then(|id| id.parse::<i64>().ok()) {
                Some(id) => Ok(UnitCategory::query()
                    .filter(UnitCategory::id.eq(id))
                    .first()
                    .await?
                    .map(|category| category.name)),
                None => Ok(None),
            },
            ("factor", Value::Decimal(Some(factor))) => Ok(Some(factor.normalized().to_string())),
            _ => Ok(format.readable(value)),
        }
    }
}

#[factory(Unit)]
pub struct UnitFactory;

impl UnitFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Unit> {
        let size = fake.unique().number(2..=100_000);
        create!(Unit {
            unit_category_id: UnitCategory::COUNT,
            name: format!("Box of {size}"),
            factor: Decimal::from(size),
        })
    }
}

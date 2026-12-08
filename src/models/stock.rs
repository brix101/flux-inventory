use std::collections::{BTreeSet, HashMap};

use laravel::db::Value;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::audit::{Audited, Format, ModelEvent, Record};
use crate::models::{Company, Product, Unit, User};

/// A company's warehouse. Every company has its main warehouse ("Main warehouse", `WH`), made
/// with the company by `stock::create_main_warehouse`.
#[model]
pub struct Warehouse {
    pub id: i64,
    pub company_id: i64,
    pub name: String,
    /// 1-8 capital letters or digits, unique in the company: the start of its locations' names.
    pub code: String,
    #[default]
    pub active: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[has_many]
    pub locations: HasMany<Location>,
}

impl Warehouse {
    pub const MAIN_NAME: &'static str = "Main warehouse";
    pub const MAIN_CODE: &'static str = "WH";
}

impl Audited for Warehouse {
    const TRACKED: &'static [(&'static str, &'static str)] =
        &[("name", "Name"), ("code", "Code"), ("active", "Active")];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("warehouse", self.id, &self.name, Some(self.company_id)))
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Updated, ["active"]) if self.active => Some("warehouse.restored"),
            (ModelEvent::Updated, ["active"]) => Some("warehouse.archived"),
            _ => None,
        }
    }
}

#[factory(Warehouse)]
pub struct WarehouseFactory;

impl WarehouseFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Warehouse> {
        let number = fake.unique().number(1..=9_999_999);
        create!(Warehouse {
            company: Company::factory(),
            name: format!("Warehouse {number}"),
            code: format!("W{number}"),
        })
    }
}

/// A place in a warehouse that holds stock, shown as "WH/Shelf A". Locations are flat: no
/// sub-locations. The company's main location (`is_main`, "WH/Stock") can't be archived.
#[model]
pub struct Location {
    pub id: i64,
    pub company_id: i64,
    pub warehouse_id: i64,
    /// Unique in its warehouse, ignoring case.
    pub name: String,
    #[default]
    pub active: bool,
    #[default]
    pub is_main: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[belongs_to]
    pub warehouse: BelongsTo<Warehouse>,
}

impl Location {
    pub const MAIN_NAME: &'static str = "Stock";

    /// "WH/Shelf A". To look up the code, use [`Location::names_of`] or [`Location::display_name`].
    pub fn full_name(&self, warehouse_code: &str) -> String {
        format!("{warehouse_code}/{}", self.name)
    }

    /// Every location of the company (archived ones too), by id, as "WH/Shelf A".
    pub async fn full_names(company_id: i64) -> laravel::Result<HashMap<i64, String>> {
        let locations = Location::query()
            .filter(Location::company_id.eq(company_id))
            .get()
            .await?;
        Location::names_of(&locations).await
    }

    /// These locations' full names, by id, as "WH/Shelf A": one warehouse query for all.
    pub async fn names_of(locations: &[Location]) -> laravel::Result<HashMap<i64, String>> {
        let warehouse_ids: BTreeSet<i64> = locations.iter().map(|location| location.warehouse_id).collect();
        let codes: HashMap<i64, String> = Warehouse::query()
            .filter(Warehouse::id.is_in(warehouse_ids))
            .get()
            .await?
            .into_iter()
            .map(|warehouse| (warehouse.id, warehouse.code))
            .collect();
        Ok(locations
            .iter()
            .map(|location| {
                let code = codes.get(&location.warehouse_id).map_or("?", String::as_str);
                (location.id, location.full_name(code))
            })
            .collect())
    }

    /// This location's full name, "WH/Shelf A", looking up its warehouse's code.
    pub async fn display_name(&self) -> laravel::Result<String> {
        let mut names = Location::names_of(std::slice::from_ref(self)).await?;
        Ok(names.remove(&self.id).unwrap_or_default())
    }

    /// The company's main location, "WH/Stock".
    pub async fn main_of(company_id: i64) -> laravel::Result<Location> {
        Location::query()
            .filter(Location::company_id.eq(company_id) & Location::is_main.eq(true))
            .first_or_fail()
            .await
    }
}

impl Audited for Location {
    const TRACKED: &'static [(&'static str, &'static str)] =
        &[("name", "Name"), ("warehouse_id", "Warehouse"), ("active", "Active")];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new(
            "location",
            self.id,
            self.display_name().await?,
            Some(self.company_id),
        ))
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Updated, ["active"]) if self.active => Some("location.restored"),
            (ModelEvent::Updated, ["active"]) => Some("location.archived"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "warehouse_id" => {
                let Some(id) = format.readable(value).and_then(|id| id.parse::<i64>().ok()) else {
                    return Ok(None);
                };
                Ok(Some(
                    Warehouse::query()
                        .filter(Warehouse::id.eq(id))
                        .first()
                        .await?
                        .map_or_else(|| format!("#{id}"), |warehouse| warehouse.name),
                ))
            }
            _ => Ok(format.readable(value)),
        }
    }
}

/// Pass `.recycle(&company)` (or use [`LocationFactory::in_warehouse`]): the location and its
/// warehouse must be in the same company.
#[factory(Location)]
pub struct LocationFactory;

impl LocationFactory {
    /// A location in this warehouse, and so in its company.
    pub fn in_warehouse(self, warehouse: &Warehouse) -> Self {
        let company_id = warehouse.company_id;
        self.for_(Location::warehouse, warehouse)
            .state(move |location, _| location.company_id(company_id))
    }

    fn definition(fake: &mut Faker) -> impl IntoCreate<Location> {
        create!(Location {
            company: Company::factory(),
            warehouse: Warehouse::factory(),
            name: format!("Shelf {}", fake.unique().number(1..=9_999_999)),
        })
    }
}

/// How much of a product a location holds, in the product's stock unit. Written only by
/// `stock::apply`; one row per product and location.
#[model]
pub struct StockLevel {
    pub id: i64,
    pub company_id: i64,
    pub product_id: i64,
    pub location_id: i64,
    #[default]
    pub quantity: Decimal,
    /// Promised to sales orders (Sprint 16); available is quantity − reserved.
    #[default]
    pub reserved: Decimal,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to]
    pub location: BelongsTo<Location>,
}

impl StockLevel {
    /// On hand − reserved.
    pub fn available(&self) -> Decimal {
        &self.quantity - &self.reserved
    }
}

/// What a stock move is. Stored as text with no check constraint, so later kinds (delivery,
/// inter-company, production) need no table change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MoveKind {
    /// Came into the company's stock at a cost: no source location.
    Receipt,
    /// Found or lost stock: exactly one end, with a reason.
    Adjustment,
    /// Between two of the company's locations.
    Transfer,
}

impl MoveKind {
    pub const ALL: [MoveKind; 3] = [MoveKind::Receipt, MoveKind::Adjustment, MoveKind::Transfer];

    pub fn label(self) -> &'static str {
        match self {
            MoveKind::Receipt => "Receipt",
            MoveKind::Adjustment => "Adjustment",
            MoveKind::Transfer => "Transfer",
        }
    }

    /// The stored and serialized value ("receipt").
    pub fn key(self) -> &'static str {
        match self {
            MoveKind::Receipt => "receipt",
            MoveKind::Adjustment => "adjustment",
            MoveKind::Transfer => "transfer",
        }
    }

    pub fn from_key(key: &str) -> Option<MoveKind> {
        MoveKind::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// The history event a move of this kind writes.
    pub fn event(self) -> &'static str {
        match self {
            MoveKind::Receipt => "stock.received",
            MoveKind::Adjustment => "stock.adjusted",
            MoveKind::Transfer => "stock.transferred",
        }
    }
}

/// Why stock was adjusted; any reason in either direction. Other needs a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentReason {
    StockCount,
    Damaged,
    LostOrStolen,
    Expired,
    Scrap,
    Found,
    Other,
}

impl AdjustmentReason {
    pub const ALL: [AdjustmentReason; 7] = [
        AdjustmentReason::StockCount,
        AdjustmentReason::Damaged,
        AdjustmentReason::LostOrStolen,
        AdjustmentReason::Expired,
        AdjustmentReason::Scrap,
        AdjustmentReason::Found,
        AdjustmentReason::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AdjustmentReason::StockCount => "Stock count",
            AdjustmentReason::Damaged => "Damaged",
            AdjustmentReason::LostOrStolen => "Lost or stolen",
            AdjustmentReason::Expired => "Expired",
            AdjustmentReason::Scrap => "Scrap",
            AdjustmentReason::Found => "Found",
            AdjustmentReason::Other => "Other",
        }
    }

    /// The stored and serialized value ("stock_count").
    pub fn key(self) -> &'static str {
        match self {
            AdjustmentReason::StockCount => "stock_count",
            AdjustmentReason::Damaged => "damaged",
            AdjustmentReason::LostOrStolen => "lost_or_stolen",
            AdjustmentReason::Expired => "expired",
            AdjustmentReason::Scrap => "scrap",
            AdjustmentReason::Found => "found",
            AdjustmentReason::Other => "other",
        }
    }

    pub fn from_key(key: &str) -> Option<AdjustmentReason> {
        AdjustmentReason::ALL.into_iter().find(|reason| reason.key() == key)
    }
}

/// One line of the stock ledger, in the product's stock unit. Written only by `stock::apply` and
/// never updated, so it has no `updated_at`.
#[model]
pub struct StockMove {
    pub id: i64,
    pub company_id: i64,
    pub product_id: i64,
    pub kind: MoveKind,
    /// None: it came into the company's stock (a receipt, found stock).
    pub from_location_id: Option<i64>,
    /// None: it left the company's stock (an adjustment out; later a delivery).
    pub to_location_id: Option<i64>,
    pub quantity: Decimal,
    /// Per stock unit: the receipt's cost, or the average cost it moved at.
    pub unit_cost: Decimal,
    /// The company's average cost of the product after the move.
    pub average_cost_after: Decimal,
    /// The company's on-hand quantity of the product, all locations, after the move.
    pub quantity_after: Decimal,
    pub reason: Option<AdjustmentReason>,
    pub note: Option<String>,
    /// The document it came from, such as a receipt; empty for manual moves.
    pub source_type: Option<String>,
    pub source_id: Option<i64>,
    pub user_id: Option<i64>,
    pub created_at: Timestamp,

    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to]
    pub from_location: BelongsTo<Option<Location>>,
    #[belongs_to]
    pub to_location: BelongsTo<Option<Location>>,
    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
}

impl StockMove {
    /// Its record type in the audit log. Hidden without `stock-movements:view`: the entries
    /// name quantities per location.
    pub const RECORD_TYPE: &'static str = "stock_move";
}

impl Audited for StockMove {
    /// No cost: a cost change is logged on the product's settings, hidden without
    /// `products:edit`.
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("quantity", "Quantity"),
        ("from_location_id", "From"),
        ("to_location_id", "To"),
        ("reason", "Reason"),
        ("note", "Note"),
    ];

    /// The quantity is shown with the product's stock unit ("10 pcs"), which `display` looks up
    /// from the product id joined to it here.
    const SHOWN_WITH: &'static [(&'static str, &'static str)] = &[("quantity", "product_id")];

    fn shown_with(_column: &'static str, value: Value<'static>, with: &Value<'static>) -> Value<'static> {
        match (&value, with) {
            (Value::Decimal(Some(quantity)), Value::BigInteger(Some(product_id))) => {
                Value::Text(Some(format!("{} {product_id}", quantity.normalized()).into()))
            }
            _ => value,
        }
    }

    async fn audit_record(&self) -> laravel::Result<Record> {
        let product = Product::query().filter(Product::id.eq(self.product_id)).first().await?;
        let label = product.map_or_else(|| format!("#{}", self.product_id), |product| product.name);
        Ok(Record::new(StockMove::RECORD_TYPE, self.id, label, Some(self.company_id)).on("product", self.product_id))
    }

    fn audit_event(&self, event: ModelEvent, _changed: &[&'static str]) -> Option<&'static str> {
        (event == ModelEvent::Created).then(|| self.kind.event())
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        let Some(text) = format.readable(value) else {
            return Ok(None);
        };
        match column {
            "quantity" => {
                let Some((quantity, product_id)) = text.split_once(' ') else {
                    return Ok(Some(text));
                };
                let unit = match product_id.parse::<i64>() {
                    Ok(id) => stock_unit_name(id).await?,
                    Err(_) => None,
                };
                Ok(Some(match unit {
                    Some(unit) => format!("{quantity} {unit}"),
                    None => quantity.to_owned(),
                }))
            }
            "from_location_id" | "to_location_id" => {
                let Ok(id) = text.parse::<i64>() else {
                    return Ok(Some(text));
                };
                let Some(location) = Location::query().filter(Location::id.eq(id)).first().await? else {
                    return Ok(Some(format!("#{id}")));
                };
                Ok(Some(location.display_name().await?))
            }
            "reason" => Ok(Some(
                AdjustmentReason::from_key(&text).map_or(text, |reason| reason.label().to_owned()),
            )),
            _ => Ok(Some(text)),
        }
    }
}

async fn stock_unit_name(product_id: i64) -> laravel::Result<Option<String>> {
    let Some(product) = Product::query().filter(Product::id.eq(product_id)).first().await? else {
        return Ok(None);
    };
    Ok(Unit::query()
        .filter(Unit::id.eq(product.stock_unit_id))
        .first()
        .await?
        .map(|unit| unit.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_kind_key_is_its_serialized_value() {
        for kind in MoveKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.key());
            assert_eq!(MoveKind::from_key(kind.key()), Some(kind));
        }
    }

    #[test]
    fn a_reason_key_is_its_serialized_value() {
        for reason in AdjustmentReason::ALL {
            assert_eq!(serde_json::to_value(reason).unwrap(), reason.key());
            assert_eq!(AdjustmentReason::from_key(reason.key()), Some(reason));
        }
    }
}

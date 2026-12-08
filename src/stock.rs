//! The stock engine. Every stock change goes through [`apply`], which checks the moves, locks
//! what they touch, writes them, and updates the stock levels and the company's average cost in
//! one `audit::transaction`.
//!
//! Lock order, never upgraded, so two moves can't deadlock:
//! 1. the moves' locations `FOR SHARE`, by id, and their `active` checked on the locked rows.
//!    Archiving or deleting a location locks it `FOR UPDATE` first (and archiving a warehouse
//!    locks its locations), so it waits for a move in flight and then sees its stock;
//! 2. the products, by id: each product's row `FOR SHARE` (or, on the company's first move of
//!    it, `FOR UPDATE` while its settings row is created);
//! 3. each product's `company_products` row `FOR UPDATE`;
//! 4. the stock levels touched, by `(location_id, product_id)`.
//!
//! The settings row is where moves of one product in one company queue up: the average cost needs
//! the company-wide on-hand quantity anyway. So:
//! - Only the engine writes `stock_levels`. Reservations (Sprint 16) go through [`apply`] or take
//!   the same `company_products` row `FOR UPDATE` first: [`totals`] and creating a level row rely
//!   on that lock, and so does the no-negative-stock guarantee.
//! - A caller moving stock of several products passes them all in one [`apply`] call: the
//!   `product_id` order holds only within a call.
//! - In one transaction, calling [`apply`] for two companies on the same product, where the second
//!   company has no settings row yet, upgrades the product lock from `FOR SHARE` to `FOR UPDATE`
//!   and can deadlock. Transfers between companies (Sprint 17) lock the products in id order up
//!   front, or create the settings rows first.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::validation::invalid;

use crate::audit;
use crate::models::{
    AdjustmentReason, Company, CompanyProduct, Location, MoveKind, Product, ProductType, StockLevel, StockMove, Unit,
    Warehouse,
};
use crate::money::round_half_up;

/// Quantities stop below this: `NUMERIC(14,3)` has 11 digits before the point.
const QUANTITY_LIMIT: i64 = 100_000_000_000;
/// Costs stop below this: `NUMERIC(14,4)` has 10 digits before the point.
const COST_LIMIT: i64 = 10_000_000_000;

/// A stock move to write, in the product's stock unit.
#[derive(Clone, Debug)]
pub struct NewMove {
    pub product_id: i64,
    pub kind: MoveKind,
    /// None: it comes into the company's stock.
    pub from: Option<i64>,
    /// None: it leaves the company's stock.
    pub to: Option<i64>,
    /// In the stock unit, above 0, at most 3 decimals.
    pub quantity: Decimal,
    /// A receipt's cost per stock unit (at most 4 decimals); None receives at the current average
    /// cost. Only a receipt sets it.
    pub unit_cost: Option<Decimal>,
    /// An adjustment's reason; Other needs a note.
    pub reason: Option<AdjustmentReason>,
    pub note: Option<String>,
    /// The document it comes from, `("receipt", 12)`; None for manual moves.
    pub source: Option<(&'static str, i64)>,
}

impl NewMove {
    /// Stock coming into `to` at `unit_cost` per stock unit (None: at the current average cost).
    pub fn receipt(product_id: i64, to: i64, quantity: Decimal, unit_cost: Option<Decimal>) -> NewMove {
        NewMove {
            unit_cost,
            ..NewMove::new(product_id, MoveKind::Receipt, None, Some(to), quantity)
        }
    }

    /// Stock found at `to`, at the current average cost.
    pub fn adjust_in(product_id: i64, to: i64, quantity: Decimal, reason: AdjustmentReason) -> NewMove {
        NewMove {
            reason: Some(reason),
            ..NewMove::new(product_id, MoveKind::Adjustment, None, Some(to), quantity)
        }
    }

    /// Stock taken out of `from` (damaged, lost, counted less), at the current average cost.
    pub fn adjust_out(product_id: i64, from: i64, quantity: Decimal, reason: AdjustmentReason) -> NewMove {
        NewMove {
            reason: Some(reason),
            ..NewMove::new(product_id, MoveKind::Adjustment, Some(from), None, quantity)
        }
    }

    /// Stock moved from one of the company's locations to another.
    pub fn transfer(product_id: i64, from: i64, to: i64, quantity: Decimal) -> NewMove {
        NewMove::new(product_id, MoveKind::Transfer, Some(from), Some(to), quantity)
    }

    pub fn with_note(mut self, note: impl Into<String>) -> NewMove {
        self.note = Some(note.into());
        self
    }

    fn new(product_id: i64, kind: MoveKind, from: Option<i64>, to: Option<i64>, quantity: Decimal) -> NewMove {
        NewMove {
            product_id,
            kind,
            from,
            to,
            quantity,
            unit_cost: None,
            reason: None,
            note: None,
            source: None,
        }
    }
}

/// Writes `moves` in order for `company`, or nothing when any is refused. Refusals are
/// validation errors on `quantity`, `product_id`, `from_location_id`, `to_location_id`,
/// `unit_cost`, `reason` or `note`. Inside a caller's `audit::transaction` it joins that save.
pub async fn apply(company: &Company, moves: Vec<NewMove>) -> laravel::Result<Vec<StockMove>> {
    if moves.is_empty() {
        return Ok(Vec::new());
    }
    audit::transaction(async move || {
        for new in &moves {
            check(new)?;
        }
        let locations = lock_locations(company, &moves).await?;
        let mut products = lock_products(company, &moves).await?;
        let mut levels = lock_levels(company, &moves).await?;

        let mut written = Vec::with_capacity(moves.len());
        for new in moves {
            let stock = products.get_mut(&new.product_id).expect("a locked product");
            if let Some(from) = new.from {
                let level = levels.get_mut(&(from, new.product_id)).expect("a locked level");
                let available = &level.quantity - &level.reserved;
                if new.quantity > available {
                    let at = &locations[&from].1;
                    invalid!(quantity => format!(
                        "Only {} {} available at {at}.",
                        available.normalized(),
                        stock.unit
                    ));
                }
                level.quantity = &level.quantity - &new.quantity;
                stock.on_hand = &stock.on_hand - &new.quantity;
            }
            if let Some(to) = new.to {
                let level = levels.get_mut(&(to, new.product_id)).expect("a locked level");
                level.quantity = &level.quantity + &new.quantity;
                stock.on_hand = &stock.on_hand + &new.quantity;
                let limit = Decimal::from(QUANTITY_LIMIT);
                if level.quantity >= limit || stock.on_hand >= limit {
                    let at = &locations[&to].1;
                    invalid!(quantity => format!("That would be more {} than can be stored at {at}.", stock.unit));
                }
            }

            let unit_cost = match (new.kind, &new.unit_cost) {
                (MoveKind::Receipt, Some(cost)) => cost.with_scale(4),
                _ => stock.average_cost.clone(),
            };
            if new.kind == MoveKind::Receipt {
                stock.average_cost = received_average(&stock.on_hand, &new.quantity, &stock.average_cost, &unit_cost);
                if stock.average_cost >= Decimal::from(COST_LIMIT) {
                    invalid!(quantity => "The average cost would be too large to store.");
                }
            }

            written.push(
                create!(StockMove {
                    company_id: company.id,
                    product_id: new.product_id,
                    kind: new.kind,
                    from_location_id: new.from,
                    to_location_id: new.to,
                    quantity: new.quantity.with_scale(3),
                    unit_cost: unit_cost,
                    average_cost_after: stock.average_cost.clone(),
                    quantity_after: stock.on_hand.with_scale(3),
                    reason: new.reason,
                    note: new.note.filter(|note| !note.trim().is_empty()),
                    source_type: new.source.map(|(source_type, _)| source_type.to_owned()),
                    source_id: new.source.map(|(_, id)| id),
                    user_id: audit::actor_id(),
                })
                .await?,
            );
        }

        for (_, level) in levels {
            if level.quantity != level.stored.quantity {
                let mut row = level.stored;
                update!(row {
                    quantity: level.quantity.with_scale(3)
                })
                .await?;
            }
        }
        for (_, stock) in products {
            if stock.settings.average_cost.normalized() != stock.average_cost.normalized() {
                let mut settings = stock.settings;
                update!(settings {
                    average_cost: stock.average_cost
                })
                .await?;
            }
        }

        Ok(written)
    })
    .await
}

/// The average cost after receiving `received` at `unit_cost`, where `on_hand_after` already
/// counts it: (on hand before × average + received × unit cost) ÷ on hand after, rounded half up
/// to 4 decimals. With nothing on hand before, the received cost.
fn received_average(on_hand_after: &Decimal, received: &Decimal, average: &Decimal, unit_cost: &Decimal) -> Decimal {
    let before = on_hand_after - received;
    if before <= Decimal::default() || on_hand_after.is_zero() {
        return unit_cost.with_scale(4);
    }
    round_half_up(&((&before * average + received * unit_cost) / on_hand_after), 4)
}

/// The checks that need no database.
fn check(new: &NewMove) -> laravel::Result<()> {
    if new.quantity <= Decimal::default() {
        invalid!(quantity => "The quantity must be above 0.");
    }
    if new.quantity.normalized().fractional_digit_count() > 3 {
        invalid!(quantity => "The quantity may have at most 3 decimals.");
    }
    if new.quantity >= Decimal::from(QUANTITY_LIMIT) {
        invalid!(quantity => "The quantity is too large.");
    }
    match (new.from, new.to) {
        (None, None) => invalid!(from_location_id => "Pick a location."),
        (Some(from), Some(to)) if from == to => invalid!(to_location_id => "Pick a different location."),
        _ => {}
    }
    match new.kind {
        MoveKind::Receipt if new.to.is_none() => invalid!(to_location_id => "Pick the location it goes into."),
        MoveKind::Receipt if new.from.is_some() => {
            invalid!(from_location_id => "A receipt comes from outside the company's stock.")
        }
        MoveKind::Transfer if new.from.is_none() => invalid!(from_location_id => "Pick the location it comes from."),
        MoveKind::Transfer if new.to.is_none() => invalid!(to_location_id => "Pick the location it goes to."),
        MoveKind::Adjustment if new.from.is_some() && new.to.is_some() => {
            invalid!(to_location_id => "An adjustment adds to or takes from one location.")
        }
        _ => {}
    }
    match (new.kind, new.reason) {
        (MoveKind::Adjustment, None) => invalid!(reason => "Pick a reason."),
        (MoveKind::Adjustment, Some(AdjustmentReason::Other))
            if new.note.as_deref().is_none_or(|note| note.trim().is_empty()) =>
        {
            invalid!(note => "Say what happened in the note.")
        }
        (MoveKind::Adjustment, Some(_)) => {}
        (_, Some(_)) => invalid!(reason => "Only an adjustment has a reason."),
        (_, None) => {}
    }
    match (new.kind, &new.unit_cost) {
        (MoveKind::Receipt, Some(cost)) if *cost < Decimal::default() => {
            invalid!(unit_cost => "The unit cost can't be negative.")
        }
        (MoveKind::Receipt, Some(cost)) if cost.normalized().fractional_digit_count() > 4 => {
            invalid!(unit_cost => "The unit cost may have at most 4 decimals.")
        }
        (MoveKind::Receipt, Some(cost)) if *cost >= Decimal::from(COST_LIMIT) => {
            invalid!(unit_cost => "The unit cost is too large.")
        }
        (MoveKind::Receipt, _) | (_, None) => {}
        (_, Some(_)) => invalid!(unit_cost => "Only a receipt sets its cost."),
    }
    Ok(())
}

/// The moves' locations, by id, with their full names, locked `FOR SHARE` in id order so none
/// is archived or deleted before the moves commit: each must be this company's and active.
async fn lock_locations(company: &Company, moves: &[NewMove]) -> laravel::Result<HashMap<i64, (Location, String)>> {
    let ids: BTreeSet<i64> = moves.iter().flat_map(|new| [new.from, new.to]).flatten().collect();
    let found = Location::query()
        .filter(Location::company_id.eq(company.id) & Location::id.is_in(ids.iter().copied()))
        .order_by(Location::id)
        .shared_lock()
        .get()
        .await?;
    let mut names = Location::names_of(&found).await?;
    let locations: HashMap<i64, (Location, String)> = found
        .into_iter()
        .map(|location| {
            let name = names.remove(&location.id).unwrap_or_default();
            (location.id, (location, name))
        })
        .collect();

    for new in moves {
        for (end, id) in [("from_location_id", new.from), ("to_location_id", new.to)] {
            let Some(id) = id else { continue };
            let message = match locations.get(&id) {
                None => "Pick a location of this company.".to_owned(),
                Some((location, name)) if !location.active => format!("{name} is archived."),
                Some(_) => continue,
            };
            invalid!(end.to_owned() => message);
        }
    }
    Ok(locations)
}

/// What the engine keeps of a product while it writes its moves.
struct ProductStock {
    settings: CompanyProduct,
    unit: String,
    on_hand: Decimal,
    average_cost: Decimal,
}

/// Locks each product and its settings row in `product_id` order, creating the row on the
/// company's first move of it. Refuses a missing product and a Service.
async fn lock_products(company: &Company, moves: &[NewMove]) -> laravel::Result<BTreeMap<i64, ProductStock>> {
    let ids: BTreeSet<i64> = moves.iter().map(|new| new.product_id).collect();
    let known = Product::query()
        .filter(Product::id.is_in(ids.iter().copied()))
        .count()
        .await?;
    if known != ids.len() as u64 {
        invalid!(product_id => "Pick a product.");
    }

    let mut products = BTreeMap::new();
    for product_id in ids {
        let (product, settings) = match CompanyProduct::for_company(company.id, product_id).await? {
            None => {
                let settings = CompanyProduct::locked_for(company.id, product_id).await?;
                let product = Product::find_or_fail(product_id).await?;
                let settings = match settings {
                    Some(settings) => lock_settings(settings.id).await?,
                    None if product.product_type == ProductType::Stocked => {
                        create!(CompanyProduct {
                            company_id: company.id,
                            product_id: product_id,
                            unit_category_id: product.unit_category_id,
                        })
                        .await?
                    }
                    None => invalid!(product_id => format!("{} is a service, so it has no stock.", product.name)),
                };
                (product, settings)
            }
            Some(settings) => {
                let product = Product::query()
                    .filter(Product::id.eq(product_id))
                    .shared_lock()
                    .first_or_fail()
                    .await?;
                (product, lock_settings(settings.id).await?)
            }
        };
        if product.product_type != ProductType::Stocked {
            invalid!(product_id => format!("{} is a service, so it has no stock.", product.name));
        }

        let unit = Unit::find_or_fail(product.stock_unit_id).await?.name;
        let (on_hand, _) = totals(company.id, product_id).await?;
        products.insert(
            product_id,
            ProductStock {
                average_cost: settings.average_cost.with_scale(4),
                settings,
                unit,
                on_hand,
            },
        );
    }
    Ok(products)
}

async fn lock_settings(id: i64) -> laravel::Result<CompanyProduct> {
    CompanyProduct::query()
        .filter(CompanyProduct::id.eq(id))
        .lock_for_update()
        .first_or_fail()
        .await
}

/// A stock level as stored, and its quantity as the moves change it.
struct WorkingLevel {
    stored: StockLevel,
    quantity: Decimal,
    reserved: Decimal,
}

/// Locks the stock levels the moves touch in `location_id` order (then `product_id`), creating
/// the missing ones.
async fn lock_levels(company: &Company, moves: &[NewMove]) -> laravel::Result<BTreeMap<(i64, i64), WorkingLevel>> {
    let keys: BTreeSet<(i64, i64)> = moves
        .iter()
        .flat_map(|new| [new.from, new.to].into_iter().flatten().map(|id| (id, new.product_id)))
        .collect();

    let mut levels = BTreeMap::new();
    for (location_id, product_id) in keys {
        let locked = StockLevel::query()
            .filter(StockLevel::location_id.eq(location_id) & StockLevel::product_id.eq(product_id))
            .lock_for_update()
            .first()
            .await?;
        let stored = match locked {
            Some(level) => level,
            None => {
                create!(StockLevel {
                    company_id: company.id,
                    product_id: product_id,
                    location_id: location_id,
                })
                .await?
            }
        };
        levels.insert(
            (location_id, product_id),
            WorkingLevel {
                quantity: stored.quantity.clone(),
                reserved: stored.reserved.clone(),
                stored,
            },
        );
    }
    Ok(levels)
}

/// Gives a new company its main warehouse, "Main warehouse" (`WH`), and returns its main
/// location, "WH/Stock". Call it wherever a company is created, next to
/// `access::create_default_groups`.
pub async fn create_main_warehouse(company: &Company) -> laravel::Result<Location> {
    audit::transaction(async || {
        let warehouse = create!(Warehouse {
            company_id: company.id,
            name: Warehouse::MAIN_NAME,
            code: Warehouse::MAIN_CODE,
        })
        .await?;
        create!(Location {
            company_id: company.id,
            warehouse_id: warehouse.id,
            name: Location::MAIN_NAME,
            is_main: true,
        })
        .await
    })
    .await
}

/// The company's on-hand and reserved quantity of the product across all its locations, in the
/// stock unit (3 decimals).
pub async fn totals(company_id: i64, product_id: i64) -> laravel::Result<(Decimal, Decimal)> {
    let levels = StockLevel::query()
        .filter(StockLevel::company_id.eq(company_id) & StockLevel::product_id.eq(product_id))
        .get()
        .await?;
    let zero = Decimal::default().with_scale(3);
    Ok(levels.iter().fold((zero.clone(), zero), |(on_hand, reserved), level| {
        (&on_hand + &level.quantity, &reserved + &level.reserved)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn a_receipt_averages_the_cost_by_quantity() {
        assert_eq!(
            received_average(&d("20"), &d("10"), &d("10.0000"), &d("12.0000")),
            d("11.0000")
        );
        // 2 at 1 and 1 at 2: 4 / 3 = 1.3333...
        assert_eq!(received_average(&d("3"), &d("1"), &d("1"), &d("2")), d("1.3333"));
        // 1 at 1 and 2 at 1.0001: 3.0002 / 3 = 1.00006.. rounds half up to 1.0001.
        assert_eq!(
            received_average(&d("3"), &d("2"), &d("1"), &d("1.0001")).to_string(),
            "1.0001"
        );
        // 1 at 1 and 1 at 1.0001: 2.0001 / 2 = 1.00005, a half, rounds up.
        assert_eq!(
            received_average(&d("2"), &d("1"), &d("1"), &d("1.0001")).to_string(),
            "1.0001"
        );
    }

    #[test]
    fn a_receipt_into_nothing_takes_its_cost() {
        assert_eq!(received_average(&d("5"), &d("5"), &d("9.9900"), &d("3.5")), d("3.5000"));
        assert_eq!(received_average(&d("0"), &d("0"), &d("1"), &d("2")), d("2.0000"));
    }
}

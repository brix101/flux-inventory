use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};
use serde::{Deserialize, Serialize};

use crate::access::Permission;
use crate::http::handlers::stock_receipts::on_form_fields;
use crate::models::{AdjustmentReason, Company, CompanyPolicy, Product, Unit, User};
use crate::stock::{self, NewMove};

/// Add to or take from the stock at a location.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Add,
    Remove,
}

/// Adjust: one product at one location, a positive quantity in its stock unit and a direction.
#[laravel::input]
pub struct AdjustmentForm {
    #[validate(required, exists(Product::id), label = "product")]
    product_id: i64,
    #[validate(required, label = "location")]
    location_id: i64,
    #[validate(required)]
    direction: Direction,
    /// In the stock unit; at most 3 decimals and below 10^11.
    #[validate(required, decimal(0, 3), min_value(0), max_value(99999999999))]
    quantity: Decimal,
    #[validate(required)]
    reason: AdjustmentReason,
    /// Other needs one (the engine says so on `note`).
    #[validate(max_length(1000))]
    note: Option<String>,
}

/// Someone who may not adjust is refused before the form is checked.
impl ValidatesRequest for AdjustmentForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::StockMovementsAdjust))
            .await
    }
}

/// Adds or removes stock of one product at a location, with a reason (`stock-movements:adjust`).
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<AdjustmentForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockMovementsAdjust))
        .await?;
    if form.quantity <= Decimal::default() {
        invalid!(quantity => "The quantity must be above 0.");
    }

    let product = Product::find_or_fail(form.product_id).await?;
    let adjustment = match form.direction {
        Direction::Add => NewMove::adjust_in(product.id, form.location_id, form.quantity.clone(), form.reason),
        Direction::Remove => NewMove::adjust_out(product.id, form.location_id, form.quantity.clone(), form.reason),
    };
    let adjustment = match form.note {
        Some(note) => adjustment.with_note(note),
        None => adjustment,
    };
    on_form_fields(
        stock::apply(&company, vec![adjustment]).await,
        &[("from_location_id", "location_id"), ("to_location_id", "location_id")],
        "",
    )?;

    let unit = Unit::find_or_fail(product.stock_unit_id).await?.name;
    let quantity = form.quantity.normalized();
    let done = match form.direction {
        Direction::Add => format!("Added {quantity} {unit} of {}.", product.name),
        Direction::Remove => format!("Removed {quantity} {unit} of {}.", product.name),
    };
    inertia::flash("toast", done)?;
    Ok(Redirect::back())
}

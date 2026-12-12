use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest, ValidatesRequest, invalid};

use crate::access::Permission;
use crate::models::{Company, CompanyPolicy, CompanyProduct, Location, Product, ProductType, Unit, User};
use crate::stock::{self, NewMove};

/// Quantities stay below this in the stock unit: `NUMERIC(14,3)` has 11 digits before the point.
const QUANTITY_LIMIT: i64 = 100_000_000_000;

/// Receive: one product into one location, in any unit of its category. The price is read apart
/// ([`ReceiptPrice`]), only from people who see costs.
#[laravel::input]
pub struct ReceiptForm {
    #[validate(required, exists(Product::id), label = "product")]
    product_id: i64,
    #[validate(required, label = "location")]
    to_location_id: i64,
    /// In `unit_id`; at most 3 decimals and below 10^11.
    #[validate(required, decimal(0, 3), min_value(0), max_value(99999999999))]
    quantity: Decimal,
    /// The unit of the quantity and price: the company's purchase unit (else the product's) when
    /// left out.
    #[validate(exists(Unit::id), label = "unit")]
    unit_id: Option<i64>,
    /// Where the stock came from: a manual receipt has no document to explain it.
    #[validate(required, max_length(1000))]
    note: String,
}

/// Someone who may not receive is refused before the form is checked. A receipt without a source
/// document needs `stock-movements:adjust`: ordinary receiving goes through purchase orders.
impl ValidatesRequest for ReceiptForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::StockMovementsAdjust))
            .await
    }
}

/// The price per `unit_id`, required from people who see costs (`products:edit`): a blank one
/// would value a first receipt at 0, and nothing revalues it. Never read from anyone else, so a
/// field they never see can't fail their receipt.
#[laravel::input]
#[validate(authenticated)]
pub struct ReceiptPrice {
    #[validate(required, decimal(0, 4), min_value(0), max_value(9999999999), label = "unit price")]
    unit_price: Decimal,
}

/// Receives one product into a location without a purchase order (`stock-movements:adjust`;
/// `stock-movements:create` is kept for Sprint 21's inter-company receipts). The quantity and price
/// are converted to the stock unit; without `products:edit` no price is read and the stock comes in
/// at the current average cost. Archived products and those hidden here aren't received.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    input: ValidRequest<ReceiptForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockMovementsAdjust))
        .await?;
    let sets_cost = user
        .can(CompanyPolicy::allows, (&company, &Permission::ProductsEdit))
        .await?;
    let form = &*input;
    let note = form.note.trim();
    if note.is_empty() {
        invalid!(note => "Say where this stock came from.");
    }
    if form.quantity <= Decimal::default() {
        invalid!(quantity => "The quantity must be above 0.");
    }

    let product = receivable(&company, form.product_id).await?;
    check_location(&company, form.to_location_id).await?;
    let stock_unit = Unit::find_or_fail(product.stock_unit_id).await?;
    let unit_id = match form.unit_id {
        Some(id) => id,
        None => CompanyProduct::for_company(company.id, product.id)
            .await?
            .and_then(|settings| settings.purchase_unit_id)
            .unwrap_or(product.purchase_unit_id),
    };
    let unit = Unit::find_or_fail(unit_id).await?;
    let quantity = Unit::to_stock(&form.quantity, &unit, &stock_unit)?;
    if quantity >= Decimal::from(QUANTITY_LIMIT) {
        invalid!(quantity => format!("That is more {} than can be stored.", stock_unit.name));
    }
    let unit_cost = if sets_cost {
        let price: ReceiptPrice = input.request().validate().await?;
        Some(Unit::price_to_stock(&price.unit_price, &unit, &stock_unit)?)
    } else {
        None
    };

    let receipt = NewMove::receipt(product.id, form.to_location_id, quantity.clone(), unit_cost).with_note(note);
    on_form_fields(
        stock::apply(&company, vec![receipt]).await,
        &[("unit_cost", "unit_price")],
        &format!("That price is too large per {}.", stock_unit.name),
    )?;

    inertia::flash(
        "toast",
        format!(
            "Received {} {} of {}.",
            quantity.normalized(),
            stock_unit.name,
            product.name
        ),
    )?;
    Ok(Redirect::back())
}

/// The product, unless it can't be received here: a Service, archived, or hidden in this company.
/// (Adjust and Transfer still take archived and hidden products, so leftover stock can be counted,
/// moved or removed.)
async fn receivable(company: &Company, product_id: i64) -> laravel::Result<Product> {
    let product = Product::find_or_fail(product_id).await?;
    let hidden = Product::query()
        .filter(Product::id.eq(product_id) & Product::hidden_in(company.id))
        .exists()
        .await?;
    if product.product_type != ProductType::Stocked {
        invalid!(product_id => format!("{} is a service, so it has no stock.", product.name));
    }
    if !product.active {
        invalid!(product_id => format!("{} is archived.", product.name));
    }
    if hidden {
        invalid!(product_id => format!("{} is hidden in this company.", product.name));
    }
    Ok(product)
}

/// The location must be this company's and active, said on the form's field before anything
/// else is checked. The engine checks it again under its lock.
async fn check_location(company: &Company, location_id: i64) -> laravel::Result<()> {
    let location = Location::query()
        .filter(Location::company_id.eq(company.id) & Location::id.eq(location_id))
        .first()
        .await?;
    match location {
        None => invalid!(to_location_id => "Pick a location of this company."),
        Some(location) if !location.active => {
            invalid!(to_location_id => format!("{} is archived.", location.display_name().await?))
        }
        Some(_) => Ok(()),
    }
}

/// The engine's refusals under the form's own field names, so each shows next to its field:
/// `renames` maps an engine key (`unit_cost`) to the form's (`unit_price`). A renamed field's
/// message becomes `renamed_message` when one is given (the engine speaks of its own field). The
/// errors keep their form.
pub(crate) fn on_form_fields<T>(
    result: laravel::Result<T>,
    renames: &[(&str, &str)],
    renamed_message: &str,
) -> laravel::Result<T> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let Some(invalid) = error.downcast_ref::<InvalidInput>() else {
        return Err(error);
    };
    let mut renamed = InvalidInput::new();
    for (field, messages) in invalid.errors() {
        match renames.iter().find(|(from, _)| from == field) {
            Some((_, to)) if !renamed_message.is_empty() => {
                renamed.add(*to, renamed_message);
            }
            Some((_, to)) => messages.iter().for_each(|message| {
                renamed.add(*to, message);
            }),
            None => messages.iter().for_each(|message| {
                renamed.add(field, message);
            }),
        }
    }
    if invalid.form() != "default" {
        renamed = renamed.for_form(invalid.form());
    }
    Err(renamed.into())
}

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};

use crate::access::Permission;
use crate::models::{Company, CompanyPolicy, Product, Unit, User};
use crate::stock::{self, NewMove};

/// Transfer: one product from one of the company's locations to another, in its stock unit.
#[laravel::input]
pub struct TransferForm {
    #[validate(required, exists(Product::id), label = "product")]
    product_id: i64,
    #[validate(required, label = "from location")]
    from_location_id: i64,
    #[validate(required, label = "to location")]
    to_location_id: i64,
    /// In the stock unit; at most 3 decimals and below 10^11.
    #[validate(required, decimal(0, 3), min_value(0), max_value(99999999999))]
    quantity: Decimal,
    #[validate(max_length(1000))]
    note: Option<String>,
}

/// Someone who may not transfer is refused before the form is checked.
impl ValidatesRequest for TransferForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::StockMovementsTransfer))
            .await
    }
}

/// Moves stock of one product between two of the company's locations (`stock-movements:transfer`).
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<TransferForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::StockMovementsTransfer))
        .await?;
    if form.quantity <= Decimal::default() {
        invalid!(quantity => "The quantity must be above 0.");
    }

    let product = Product::find_or_fail(form.product_id).await?;
    let transfer = NewMove::transfer(
        product.id,
        form.from_location_id,
        form.to_location_id,
        form.quantity.clone(),
    );
    let transfer = match form.note {
        Some(note) => transfer.with_note(note),
        None => transfer,
    };
    stock::apply(&company, vec![transfer]).await?;

    let unit = Unit::find_or_fail(product.stock_unit_id).await?.name;
    inertia::flash(
        "toast",
        format!("Moved {} {unit} of {}.", form.quantity.normalized(), product.name),
    )?;
    Ok(Redirect::back())
}

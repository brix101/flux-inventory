use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde::Serialize;

use crate::access::Permission;
use crate::models::{Company, CompanyPolicy, Product, User};

const LIMIT: u64 = 20;
/// Longer terms are cut to this many characters rather than refused: a lenient query turns a
/// refused `q` into no term, which would answer with the first 20 products.
const MAX_TERM_CHARS: usize = 100;

#[laravel::query]
pub struct ProductSearch {
    q: Option<String>,
}

impl ProductSearch {
    fn term(&self) -> Option<&str> {
        let q = self.q.as_deref()?;
        Some(q.char_indices().nth(MAX_TERM_CHARS).map_or(q, |(end, _)| &q[..end]))
    }
}

/// A record picker option (`RecordOption` in `components/fields/record-picker.tsx`).
#[derive(Serialize)]
pub struct ProductOption {
    value: i64,
    label: String,
    description: String,
}

/// Products active here and not archived, matching the name, SKU or barcode; an exact SKU (any
/// letter case) or barcode first, then by name. Never cached: what a user may see changes with
/// their access.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(search): Query<ProductSearch>,
) -> laravel::Result<Response> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;

    let products = Product::query()
        .filter(Product::active.eq(true) & !Product::hidden_in(company.id))
        .when_some(search.term(), |q, term| {
            q.filter(Product::name.contains(term) | Product::sku.contains(term) | Product::barcode.contains(term))
                .order_by(db::raw!(
                    "case when lower(sku) = lower({term}) or barcode = {term} then 0 else 1 end"
                ))
        })
        .order_by(Product::name)
        .order_by(Product::id)
        .limit(LIMIT)
        .get()
        .await?;

    let options: Vec<ProductOption> = products
        .into_iter()
        .map(|product| ProductOption {
            value: product.id,
            label: product.name,
            description: product.sku,
        })
        .collect();

    Ok(Json(options).with_header("cache-control", "private, no-store"))
}

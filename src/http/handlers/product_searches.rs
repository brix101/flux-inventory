use std::collections::{HashMap, HashSet};

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde::Serialize;

use crate::access::Permission;
use crate::models::{Company, CompanyPolicy, CompanyProduct, Product, ProductType, Unit, User};

const LIMIT: u64 = 20;
/// Longer terms are cut to this many characters rather than refused: a lenient query turns a
/// refused `q` into no term, which would answer with the first 20 products.
const MAX_TERM_CHARS: usize = 100;

#[laravel::query]
pub struct ProductSearch {
    q: Option<String>,
    /// `1` for the stock pickers: Stocked products only, each with its units.
    stocked: Option<String>,
    /// One product, for a stock dialog that needs a picked product's units.
    id: Option<i64>,
    /// `1` for a list's Product filter: archived and hidden-here products too, marked as such.
    archived: Option<String>,
}

impl ProductSearch {
    fn stocked(&self) -> bool {
        self.stocked.as_deref() == Some("1")
    }

    fn with_archived(&self) -> bool {
        self.archived.as_deref() == Some("1")
    }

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
    /// Only for `stocked=1`.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    units: Option<StockUnits>,
}

/// What the stock dialogs need of a picked product: its stock unit, for every quantity, and the
/// unit Receive starts with (this company's purchase unit, else the product's).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StockUnits {
    unit_category_id: i64,
    stock_unit_id: i64,
    stock_unit: String,
    purchase_unit_id: i64,
}

/// Products active here and not archived, matching the name, SKU or barcode; an exact SKU (any
/// letter case) or barcode first, then by name. With `stocked=1`, only Stocked products, each with
/// its units; with `id`, only that product; with `archived=1` (a list's Product filter, which finds
/// the products of old documents), archived and hidden-here products too, "Archived" or "Hidden
/// here" after their SKU. Never cached: what a user may see changes with their access.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(search): Query<ProductSearch>,
) -> laravel::Result<Response> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;

    let with_archived = search.with_archived();
    let products = Product::query()
        .when(!with_archived, |q| {
            q.filter(Product::active.eq(true) & !Product::hidden_in(company.id))
        })
        .when(search.stocked(), |q| {
            q.filter(Product::product_type.eq(ProductType::Stocked))
        })
        .when_some(search.id, |q, id| q.filter(Product::id.eq(id)))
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

    let units = if search.stocked() {
        Some(StockUnitsOf::load(&company, &products).await?)
    } else {
        None
    };
    let hidden_ids = if with_archived {
        hidden_here(&company, &products).await?
    } else {
        HashSet::new()
    };
    let options: Vec<ProductOption> = products
        .into_iter()
        .map(|product| {
            let state = if !product.active {
                Some("Archived")
            } else {
                hidden_ids.contains(&product.id).then_some("Hidden here")
            };
            ProductOption {
                units: units.as_ref().map(|units| units.of(&product)),
                value: product.id,
                label: product.name,
                description: match state {
                    Some(state) if product.sku.trim().is_empty() => state.to_owned(),
                    Some(state) => format!("{} · {state}", product.sku),
                    None => product.sku,
                },
            }
        })
        .collect();

    Ok(Json(options).with_header("cache-control", "private, no-store"))
}

/// The products found that this company hides (Hide here).
async fn hidden_here(company: &Company, products: &[Product]) -> laravel::Result<HashSet<i64>> {
    let ids: Vec<i64> = products.iter().map(|product| product.id).collect();
    Ok(CompanyProduct::query()
        .filter(
            CompanyProduct::company_id.eq(company.id)
                & CompanyProduct::product_id.is_in(ids)
                & CompanyProduct::active.eq(false),
        )
        .get()
        .await?
        .into_iter()
        .map(|row| row.product_id)
        .collect())
}

/// The unit names and this company's purchase units, for the products found.
struct StockUnitsOf {
    names: HashMap<i64, String>,
    purchase_units: HashMap<i64, i64>,
}

impl StockUnitsOf {
    async fn load(company: &Company, products: &[Product]) -> laravel::Result<Self> {
        let ids: Vec<i64> = products.iter().map(|product| product.id).collect();
        let purchase_units = CompanyProduct::query()
            .filter(CompanyProduct::company_id.eq(company.id) & CompanyProduct::product_id.is_in(ids))
            .get()
            .await?
            .into_iter()
            .filter_map(|row| Some((row.product_id, row.purchase_unit_id?)))
            .collect();
        let names = Unit::query()
            .get()
            .await?
            .into_iter()
            .map(|unit| (unit.id, unit.name))
            .collect();
        Ok(StockUnitsOf { names, purchase_units })
    }

    fn of(&self, product: &Product) -> StockUnits {
        StockUnits {
            unit_category_id: product.unit_category_id,
            stock_unit_id: product.stock_unit_id,
            stock_unit: self.names.get(&product.stock_unit_id).cloned().unwrap_or_default(),
            purchase_unit_id: self
                .purchase_units
                .get(&product.id)
                .copied()
                .unwrap_or(product.purchase_unit_id),
        }
    }
}

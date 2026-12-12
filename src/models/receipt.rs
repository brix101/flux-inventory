use laravel::model::{BelongsTo, HasMany, model};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;

use crate::models::{Company, Location, Product, PurchaseOrder, PurchaseOrderLine, StockMove, Unit, User};

/// Goods received against one purchase order into one location (Sprint 15). Written only by
/// `receiving::receive`, never edited or deleted: a mistake is fixed with Adjust, and the PO keeps
/// its received quantity. Not audited itself: each receipt writes one `po.received` entry on its PO,
/// and its stock moves their `stock.received` entries on the products.
#[model]
pub struct Receipt {
    pub id: i64,
    pub company_id: i64,
    /// `RCPT2600001`, from `numbering::next(&company, "RCPT")`; unique in the company.
    pub number: String,
    pub purchase_order_id: i64,
    /// An active location of the company when received; every line went there.
    pub location_id: i64,
    /// The supplier's own reference (their delivery receipt number), up to 64 characters.
    pub supplier_reference: Option<String>,
    pub notes: Option<String>,
    pub received_by: Option<i64>,
    /// The time of Receive: no back-dating (decided 2026-12-11).
    pub received_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[belongs_to]
    pub purchase_order: BelongsTo<PurchaseOrder>,
    #[belongs_to]
    pub location: BelongsTo<Location>,
    #[belongs_to(foreign_key = "received_by")]
    pub receiver: BelongsTo<Option<User>>,
    #[has_many]
    pub lines: HasMany<ReceiptLine>,
}

impl Receipt {
    /// The source type of its stock moves (`stock_moves.source_type`), and its key in links.
    pub const SOURCE_TYPE: &'static str = "receipt";

    /// The document type `numbering::next` numbers it with.
    pub const NUMBER_CODE: &'static str = "RCPT";

    /// The noun of a taken number's error: "RCPT2600004 was just taken by another receipt."
    pub const NOUN: &'static str = "receipt";

    /// The longest supplier's reference.
    pub const MAX_REFERENCE: usize = 64;
}

/// One PO line received on a receipt, in the PO line's unit. A stocked product's line has its
/// quantity in the stock unit, its cost per stock unit and its stock move; a Service line has none
/// of the three (a database check holds them together).
#[model]
pub struct ReceiptLine {
    pub id: i64,
    pub company_id: i64,
    pub receipt_id: i64,
    /// The receipt's PO, copied so the database holds the PO line to it.
    pub purchase_order_id: i64,
    pub purchase_order_line_id: i64,
    pub product_id: i64,
    /// Above 0, 3 decimals, in `unit_id`.
    pub quantity: Decimal,
    /// The PO line's unit, copied.
    pub unit_id: i64,
    /// The PO line's saved factor, copied.
    pub unit_factor: Decimal,
    /// `purchasing::line_to_stock(quantity, unit_factor, stock unit)`; None for a Service.
    pub stock_quantity: Option<Decimal>,
    /// `purchasing::cost_per_stock_unit(unit price, unit_factor, stock unit)`; None for a Service.
    pub unit_cost: Option<Decimal>,
    /// The receipt move it made; None for a Service.
    pub stock_move_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub receipt: BelongsTo<Receipt>,
    #[belongs_to]
    pub purchase_order_line: BelongsTo<PurchaseOrderLine>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to]
    pub unit: BelongsTo<Unit>,
    #[belongs_to]
    pub stock_move: BelongsTo<Option<StockMove>>,
}

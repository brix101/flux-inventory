use laravel::db::AnyTransaction;

/// Receiving (Sprint 15): receipts against purchase orders and their lines, each company's
/// over-receipt tolerance, who closed a PO with No backorder, the expected date a late-PO
/// notification last went out for, and the `late` notification kind.
///
/// A receipt line holds its receipt and PO line in the same PO and company through composite keys
/// `(company_id, purchase_order_id, x_id)`, so a line can never point at another PO's line; the PO
/// line's key also carries its product and unit, so the receipt line's copies must match them. A
/// Service line has no stock quantity, cost or move: the three are set or empty together.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("companies", |table| {
            // How far above the ordered quantity a PO line may be received, in percent (0 to 100).
            table.decimal("receipt_tolerance", 5, 2).default(0);
        })
        .await?;

    tx.schema()
        .alter("purchase_orders", |table| {
            // No backorder: who set a partially received PO to received, and when.
            table
                .foreign_id("closed_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("closed_at").nullable();
            // The expected date the late notification went out for; a moved date that passes
            // again notifies once more.
            table.date("late_notified_for").nullable();

            table.index(["closed_by"]);
        })
        .await?;

    tx.schema()
        .alter("purchase_order_lines", |table| {
            // Target of the receipt lines' composite key: a line of this PO in this company, with
            // this product and unit.
            table.unique(["company_id", "purchase_order_id", "id", "product_id", "unit_id"]);
        })
        .await?;

    tx.schema()
        .alter("stock_moves", |table| {
            // Target of the receipt lines' composite key.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("receipts", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            // From `numbering::next(&company, "RCPT")` in the receive's transaction.
            table.string("number").length(40);
            table.foreign_id("purchase_order_id");
            // Where every line went: one location per receipt.
            table.foreign_id("location_id");
            // The supplier's own reference, such as their delivery receipt number.
            table.string("supplier_reference").length(64).nullable();
            table.text("notes").nullable();
            table
                .foreign_id("received_by")
                .nullable()
                .references("users")
                .null_on_delete();
            // The time of Receive: no back-dating.
            table.timestamp("received_at");
            table.timestamps();

            table.unique(["company_id", "number"]);
            // Target of the lines' composite key.
            table.unique(["company_id", "purchase_order_id", "id"]);
            table.index(["purchase_order_id"]);
            table.index(["location_id"]);
            table.index(["received_by"]);
            table.index(["company_id", "received_at"]);
            table
                .foreign(["company_id", "purchase_order_id"])
                .references("purchase_orders", ["company_id", "id"])
                .restrict_on_delete();
            table
                .foreign(["company_id", "location_id"])
                .references("locations", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    tx.schema()
        .create("receipt_lines", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("receipt_id");
            // The receipt's PO, copied so the keys below hold the PO line to the same PO.
            table.foreign_id("purchase_order_id");
            table.foreign_id("purchase_order_line_id");
            table.foreign_id("product_id").constrained().restrict_on_delete();
            // In `unit_id`, the PO line's unit.
            table.decimal("quantity", 14, 3);
            table.foreign_id("unit_id").references("units").restrict_on_delete();
            // The PO line's saved factor, copied.
            table.decimal("unit_factor", 14, 6);
            // In the product's stock unit, and its cost per stock unit; empty for a Service.
            table.decimal("stock_quantity", 14, 3).nullable();
            table.decimal("unit_cost", 14, 4).nullable();
            table.foreign_id("stock_move_id").nullable();
            table.timestamps();

            // A PO line appears once in a receipt.
            table.unique(["receipt_id", "purchase_order_line_id"]);
            table.unique(["stock_move_id"]);
            table.index(["purchase_order_line_id"]);
            table.index(["company_id", "product_id"]);
            table.index(["product_id"]);
            table.index(["unit_id"]);
            table
                .foreign(["company_id", "purchase_order_id", "receipt_id"])
                .references("receipts", ["company_id", "purchase_order_id", "id"])
                .restrict_on_delete();
            table
                .foreign([
                    "company_id",
                    "purchase_order_id",
                    "purchase_order_line_id",
                    "product_id",
                    "unit_id",
                ])
                .references(
                    "purchase_order_lines",
                    ["company_id", "purchase_order_id", "id", "product_id", "unit_id"],
                )
                .restrict_on_delete();
            table
                .foreign(["company_id", "stock_move_id"])
                .references("stock_moves", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    for statement in [
        "alter table companies add constraint companies_receipt_tolerance_check \
         check (receipt_tolerance between 0 and 100)",
        "alter table purchase_orders add constraint purchase_orders_closed_check \
         check (closed_at is null or state = 'received')",
        "alter table purchase_orders add constraint purchase_orders_closed_by_check \
         check (closed_by is null or closed_at is not null)",
        "alter table receipts add constraint receipts_number_check check (btrim(number) <> '')",
        "alter table receipt_lines add constraint receipt_lines_quantity_check \
         check (quantity > 0 and unit_factor > 0)",
        "alter table receipt_lines add constraint receipt_lines_stock_check \
         check ((stock_quantity is null) = (unit_cost is null) \
         and (unit_cost is null) = (stock_move_id is null) \
         and (stock_quantity is null or stock_quantity > 0) \
         and (unit_cost is null or unit_cost >= 0))",
        "alter table notifications drop constraint notifications_kind_check",
        "alter table notifications add constraint notifications_kind_check \
         check (kind in ('mentioned', 'check_requested', 'approval_requested', 'approval_decided', 'late'))",
    ] {
        tx.query(statement).statement().await?;
    }

    // Inventory: User receives against POs from now on (decided 2026-12-11), with History.
    crate::access::grant_receiving_to_inventory_users(tx).await
}

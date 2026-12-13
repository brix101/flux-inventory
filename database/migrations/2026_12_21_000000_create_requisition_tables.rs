use laravel::db::AnyTransaction;

/// Requisitions (Sprint 17): a company's request for stock, approved like a purchase order and
/// turned into draft POs, one per supplier. No prices: the PO lines get them.
///
/// Links inside a company use composite keys `(company_id, x_id)`: a line's requisition, the PO
/// line it became, the requisition's current approval, and a PO's requisition. A line's unit is held
/// to the product's unit category like a PO line's.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("purchase_order_lines", |table| {
            // Target of the requisition lines' composite key.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("requisitions", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            // From `numbering::next(&company, "REQ")`, given on create; unique per company only.
            table.string("number").length(40);
            table.string("state").length(32).default("draft");
            table.date("needed_by").nullable();
            // Why the stock is needed, up to 500 characters.
            table.text("reason").nullable();
            table
                .foreign_id("created_by")
                .nullable()
                .references("users")
                .null_on_delete();
            // Everyone who changed the lines since the last approval: "own" for approval, like
            // the creator. Approving empties it. No foreign key, as on purchase orders.
            table.jsonb("editor_ids").default("[]");
            // The current approval request (open or decided), if any.
            table.foreign_id("approval_id").nullable();
            table.timestamp("approved_at").nullable();
            // Create purchase orders: who turned it into POs, and when.
            table
                .foreign_id("ordered_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("ordered_at").nullable();
            table
                .foreign_id("cancelled_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("cancelled_at").nullable();
            table.text("cancel_reason").nullable();
            table.timestamps();

            table.unique(["company_id", "number"]);
            // Target of the lines' and purchase orders' composite keys.
            table.unique(["company_id", "id"]);
            table.index(["company_id", "state"]);
            table.index(["created_by"]);
            table.index(["ordered_by"]);
            table.index(["cancelled_by"]);
            table.index(["approval_id"]);
            table
                .foreign(["company_id", "approval_id"])
                .references("approvals", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    tx.schema()
        .create("requisition_lines", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("requisition_id");
            table.integer("position");
            table.foreign_id("product_id");
            // The product's, copied so the keys below hold the unit to its category.
            table.foreign_id("unit_category_id");
            // Above 0, in `unit_id`.
            table.decimal("quantity", 14, 3);
            table.foreign_id("unit_id");
            // The supplier to order from; needed by Create purchase orders, not before.
            table
                .foreign_id("supplier_id")
                .nullable()
                .references("partners")
                .restrict_on_delete();
            // Up to 200 characters.
            table.string("note").length(200).nullable();
            // The PO line Create purchase orders made from it. Its key is added below: deleting
            // that line from its draft PO only unlinks this one.
            table.foreign_id("purchase_order_line_id").nullable();
            table.timestamps();

            table.index(["requisition_id", "position"]);
            table.index(["company_id", "product_id"]);
            table.index(["product_id"]);
            table.index(["unit_id"]);
            table.index(["supplier_id"]);
            // A PO line comes from one requisition line at most.
            table.unique(["purchase_order_line_id"]);
            table
                .foreign(["company_id", "requisition_id"])
                .references("requisitions", ["company_id", "id"])
                .restrict_on_delete();
            table
                .foreign(["product_id", "unit_category_id"])
                .references("products", ["id", "unit_category_id"])
                .restrict_on_delete();
            table
                .foreign(["unit_category_id", "unit_id"])
                .references("units", ["unit_category_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    tx.schema()
        .alter("purchase_orders", |table| {
            // The requisition it was made from (Create purchase orders), if any.
            table.foreign_id("requisition_id").nullable();

            table.index(["requisition_id"]);
            table
                .foreign(["company_id", "requisition_id"])
                .references("requisitions", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    for statement in [
        "alter table requisitions add constraint requisitions_state_check \
         check (state in ('draft', 'to_approve', 'approved', 'ordered', 'cancelled'))",
        "alter table requisitions add constraint requisitions_number_check check (btrim(number) <> '')",
        "alter table requisitions add constraint requisitions_reason_check \
         check (reason is null or char_length(reason) <= 500)",
        "alter table requisitions add constraint requisitions_cancel_reason_check \
         check (cancel_reason is null or char_length(cancel_reason) <= 500)",
        "alter table requisitions add constraint requisitions_cancelled_check \
         check ((state = 'cancelled') = (cancelled_at is not null))",
        "alter table requisitions add constraint requisitions_approved_check \
         check (state not in ('approved', 'ordered') or approved_at is not null)",
        "alter table requisitions add constraint requisitions_ordered_check \
         check ((state = 'ordered') = (ordered_at is not null))",
        "alter table requisition_lines add constraint requisition_lines_quantity_check check (quantity > 0)",
        "alter table requisition_lines add constraint requisition_lines_position_check check (position >= 0)",
        // Only the line's link is cleared (Postgres 15+ column list), never its company.
        "alter table requisition_lines add constraint requisition_lines_purchase_order_line_foreign \
         foreign key (company_id, purchase_order_line_id) references purchase_order_lines (company_id, id) \
         on delete set null (purchase_order_line_id)",
    ] {
        tx.query(statement).statement().await?;
    }

    // Inventory: User asks for stock from now on (decided 2026-12-13), with History.
    crate::access::grant_requisitions_to_inventory_users(tx).await
}

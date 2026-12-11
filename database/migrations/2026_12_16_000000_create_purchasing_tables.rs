use laravel::db::AnyTransaction;

/// Purchasing (Sprint 14): supplier prices every company shares (Odoo's vendor list), each
/// company's purchase orders and their lines, the approvals POs (and later requisitions and
/// quotations) wait on, and each group's PO approval limit.
///
/// Links inside a company use composite keys `(company_id, x_id)`; a line's and a supplier
/// price's unit is held to the product's unit category like `company_products`' purchase unit.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("groups", |table| {
            // In the company's currency; empty means no limit. Only counts on a group that gives
            // `purchase-orders:approve`.
            table.decimal("po_approval_limit", 14, 2).nullable();
        })
        .await?;

    tx.schema()
        .create("supplier_products", |table| {
            table.id();
            table
                .foreign_id("supplier_id")
                .references("partners")
                .restrict_on_delete();
            table.foreign_id("product_id");
            // The product's, copied so the keys below hold the unit to its category.
            table.foreign_id("unit_category_id");
            // The company it was added in: a label only, changed by a super admin.
            table
                .foreign_id("owner_company_id")
                .references("companies")
                .restrict_on_delete();
            // The supplier's own code for the product.
            table.string("supplier_code").length(64).nullable();
            table.foreign_id("unit_id");
            // Per `unit_id`, in `currency`; it fills in only where the company's currency matches.
            table.decimal("price", 14, 4);
            table.string("currency").length(3);
            // A hint only: below it the price still fills in.
            table.decimal("min_quantity", 14, 3).nullable();
            table.integer("lead_time_days").nullable();
            table.timestamps();

            table.unique(["supplier_id", "product_id", "currency"]);
            table.index(["product_id"]);
            table.index(["unit_id"]);
            table.index(["owner_company_id"]);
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

    // Created before the documents that point at their current request.
    tx.schema()
        .create("approvals", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            // The document's audit record type (`purchase_order`) and id; no foreign key, as one
            // table serves several kinds of documents.
            table.string("record_type").length(64);
            table.big_integer("record_id");
            // `[{code, text}]`: why it needs approving ("Over your limit of 50,000.00").
            table.jsonb("reasons").default("[]");
            // The document's total when it was asked, in the company's currency.
            table.decimal("amount", 14, 2);
            table
                .foreign_id("requested_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("requested_at");
            table.text("request_note").nullable();
            // The approver the requester picked, if any; any eligible approver may still decide.
            table
                .foreign_id("approver_id")
                .nullable()
                .references("users")
                .null_on_delete();
            table.string("state").length(16).default("open");
            table
                .foreign_id("decided_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("decided_at").nullable();
            // Required when refused: the reason the requester sees.
            table.text("decision_note").nullable();
            table.timestamps();

            table.index(["company_id", "state"]);
            table.index(["record_type", "record_id"]);
            table.index(["requested_by"]);
            table.index(["approver_id"]);
            table.index(["decided_by"]);
            // Target of the documents' `approval_id` keys.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("purchase_orders", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            // From `numbering::next(&company, "PO")`, given on create; unique per company only.
            table.string("number").length(40);
            table
                .foreign_id("supplier_id")
                .references("partners")
                .restrict_on_delete();
            table.string("state").length(32).default("draft");
            table.date("expected_date").nullable();
            table.text("notes").nullable();
            // Equal until taxes (Sprint 16). Calculated by the server on every save.
            table.decimal("untaxed_total", 14, 2).default(0);
            table.decimal("total", 14, 2).default(0);
            table
                .foreign_id("created_by")
                .nullable()
                .references("users")
                .null_on_delete();
            // Who last changed the supplier or a line: "own" for approval, like the creator.
            table
                .foreign_id("lines_changed_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("approved_at").nullable();
            // The current approval request (open or decided), if any.
            table.foreign_id("approval_id").nullable();
            table
                .foreign_id("cancelled_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("cancelled_at").nullable();
            table.text("cancel_reason").nullable();
            table.timestamps();

            table.unique(["company_id", "number"]);
            // Target of the lines' composite key.
            table.unique(["company_id", "id"]);
            table.index(["company_id", "state"]);
            table.index(["supplier_id"]);
            table.index(["created_by"]);
            table.index(["lines_changed_by"]);
            table.index(["cancelled_by"]);
            table.index(["approval_id"]);
            table
                .foreign(["company_id", "approval_id"])
                .references("approvals", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    tx.schema()
        .create("purchase_order_lines", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("purchase_order_id");
            table.integer("position");
            table.foreign_id("product_id");
            // The product's, copied so the keys below hold the unit to its category.
            table.foreign_id("unit_category_id");
            // The product's name until edited.
            table.string("description");
            // Copied from the supplier price.
            table.string("supplier_code").length(64).nullable();
            table.decimal("quantity", 14, 3);
            table.foreign_id("unit_id");
            // The unit's factor when saved, so a later change to the unit never alters this line.
            table.decimal("unit_factor", 14, 6);
            // Per `unit_id`, in the company's currency.
            table.decimal("unit_price", 14, 4);
            // Quantity × unit price, rounded half up once (`purchasing::line_total`).
            table.decimal("line_total", 14, 2);
            // In `unit_id`; 0 until receiving (Sprint 15).
            table.decimal("received_quantity", 14, 3).default(0);
            table.timestamps();

            table.index(["purchase_order_id", "position"]);
            table.index(["company_id", "product_id"]);
            table.index(["product_id"]);
            table.index(["unit_id"]);
            table
                .foreign(["company_id", "purchase_order_id"])
                .references("purchase_orders", ["company_id", "id"])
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

    for statement in [
        "alter table groups add constraint groups_po_approval_limit_check \
         check (po_approval_limit is null or po_approval_limit >= 0)",
        "alter table supplier_products add constraint supplier_products_numbers_check \
         check (price >= 0 and (min_quantity is null or min_quantity > 0) \
         and (lead_time_days is null or lead_time_days between 0 and 365))",
        "alter table supplier_products add constraint supplier_products_currency_check \
         check (currency ~ '^[A-Z]{3}$')",
        "alter table approvals add constraint approvals_state_check \
         check (state in ('open', 'approved', 'refused', 'withdrawn'))",
        "alter table approvals add constraint approvals_amount_check check (amount >= 0)",
        "alter table approvals add constraint approvals_decided_check \
         check ((state = 'open') = (decided_at is null))",
        "alter table approvals add constraint approvals_refusal_reason_check \
         check (state <> 'refused' or (decision_note is not null and btrim(decision_note) <> ''))",
        // One open request per document. `company_id` leads, so one company's open request can
        // never block another's.
        "create unique index approvals_one_open_per_record \
         on approvals (company_id, record_type, record_id) where state = 'open'",
        "alter table purchase_orders add constraint purchase_orders_state_check \
         check (state in ('draft', 'to_approve', 'approved', 'partially_received', 'received', 'cancelled'))",
        "alter table purchase_orders add constraint purchase_orders_totals_check \
         check (untaxed_total >= 0 and total >= 0)",
        "alter table purchase_orders add constraint purchase_orders_cancelled_check \
         check ((state = 'cancelled') = (cancelled_at is not null))",
        "alter table purchase_orders add constraint purchase_orders_approved_check \
         check (state not in ('approved', 'partially_received', 'received') or approved_at is not null)",
        "alter table purchase_order_lines add constraint purchase_order_lines_quantity_check \
         check (quantity > 0 and received_quantity >= 0)",
        "alter table purchase_order_lines add constraint purchase_order_lines_price_check \
         check (unit_price >= 0 and line_total >= 0 and unit_factor > 0)",
        "alter table purchase_order_lines add constraint purchase_order_lines_position_check \
         check (position >= 0)",
        "alter table notifications drop constraint notifications_kind_check",
        "alter table notifications add constraint notifications_kind_check \
         check (kind in ('mentioned', 'check_requested', 'approval_requested', 'approval_decided'))",
        // The new default permissions for every company's existing Purchase: Manager (new
        // companies get them from `access::DEFAULT_GROUPS`), only where it still holds the matching
        // approve permission: an admin who took approving away doesn't get self-approval back.
        // No history: it's the app's own change.
        "insert into group_permissions (group_id, permission) \
         select g.id, p.permission from groups g \
         cross join (values ('purchase-orders:approve-own', 'purchase-orders:approve'), \
                            ('requisitions:approve-own', 'requisitions:approve')) as p(permission, needs) \
         where g.key = 'purchase_manager' \
         and exists (select 1 from group_permissions held \
                     where held.group_id = g.id and held.permission = p.needs) \
         on conflict (group_id, permission) do nothing",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

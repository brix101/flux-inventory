use laravel::db::AnyTransaction;

/// Taxes (Sprint 17): each company's own taxes, a product's default sales and purchase tax per
/// company, and the tax columns of purchase order lines and purchase orders.
///
/// A tax used on any line keeps its rate and included flag for good (make a new tax instead): the
/// app enforces that (Settings → Taxes, slice C2), not the database. Links inside a company use
/// composite keys `(company_id, tax_id)`, so another company's tax can't be picked. A used tax
/// can't be deleted: the keys refuse it, checked at the end of the statement so deleting a whole
/// company still cascades.
///
/// Existing PO lines get no tax and keep their totals: `line_untaxed = line_total`,
/// `line_tax = 0`, and every PO's `tax_total = 0` (no history; the values don't change).
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("taxes", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            // Unique in the company ignoring case (index below), up to 64 characters.
            table.string("name").length(64);
            // In percent, 0 to 100.
            table.decimal("rate", 5, 2);
            // The line's price already holds the tax: tax = total × rate ÷ (100 + rate).
            table.boolean("included_in_price").default(false);
            table.boolean("active").default(true);
            // At most one of each per company (partial unique indexes below).
            table.boolean("default_sales").default(false);
            table.boolean("default_purchases").default(false);
            table.timestamps();

            // Target of the composite keys below.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .alter("company_products", |table| {
            // This company's default taxes for the product.
            table.foreign_id("sales_tax_id").nullable();
            table.foreign_id("purchase_tax_id").nullable();

            table.index(["sales_tax_id"]);
            table.index(["purchase_tax_id"]);
            table
                .foreign(["company_id", "sales_tax_id"])
                .references("taxes", ["company_id", "id"])
                .no_action_on_delete();
            table
                .foreign(["company_id", "purchase_tax_id"])
                .references("taxes", ["company_id", "id"])
                .no_action_on_delete();
        })
        .await?;

    tx.schema()
        .alter("purchase_order_lines", |table| {
            // One tax or none per line; its rate and included flag are copied with each save.
            table.foreign_id("tax_id").nullable();
            table.decimal("tax_rate", 5, 2).nullable();
            table.boolean("tax_included").nullable();
            // Each rounded half up once per line (`taxes::line_amounts`); `line_total` is with
            // tax. Not null with a default 0 once filled below.
            table.decimal("line_untaxed", 14, 2).nullable();
            table.decimal("line_tax", 14, 2).nullable();

            table.index(["tax_id"]);
            table
                .foreign(["company_id", "tax_id"])
                .references("taxes", ["company_id", "id"])
                .no_action_on_delete();
        })
        .await?;

    tx.schema()
        .alter("purchase_orders", |table| {
            // The sum of the lines' rounded `line_tax` (`taxes::totals`).
            table.decimal("tax_total", 14, 2).nullable();
        })
        .await?;

    crate::taxes::backfill_purchase_orders(tx).await?;

    tx.schema()
        .alter("purchase_order_lines", |table| {
            table.decimal("line_untaxed", 14, 2).default(0).change();
            table.decimal("line_tax", 14, 2).default(0).change();
        })
        .await?;

    tx.schema()
        .alter("purchase_orders", |table| {
            table.decimal("tax_total", 14, 2).default(0).change();
        })
        .await?;

    for statement in [
        "create unique index taxes_company_name_unique on taxes (company_id, lower(name))",
        "create unique index taxes_one_default_sales on taxes (company_id) where default_sales",
        "create unique index taxes_one_default_purchases on taxes (company_id) where default_purchases",
        "alter table taxes add constraint taxes_name_check check (btrim(name) <> '')",
        "alter table taxes add constraint taxes_rate_check check (rate >= 0 and rate <= 100)",
        // An archived tax is never a company default.
        "alter table taxes add constraint taxes_default_active_check \
         check (active or not (default_sales or default_purchases))",
        "alter table purchase_order_lines add constraint purchase_order_lines_tax_rate_check \
         check (tax_rate is null or (tax_rate >= 0 and tax_rate <= 100))",
        // A line with a tax carries its copied rate and flag; a line without one carries neither.
        "alter table purchase_order_lines add constraint purchase_order_lines_tax_copy_check \
         check ((tax_id is null) = (tax_rate is null) and (tax_id is null) = (tax_included is null))",
        "alter table purchase_order_lines add constraint purchase_order_lines_line_tax_check \
         check (line_untaxed >= 0 and line_tax >= 0)",
        "alter table purchase_orders add constraint purchase_orders_tax_total_check check (tax_total >= 0)",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

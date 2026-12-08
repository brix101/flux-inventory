use laravel::db::AnyTransaction;

/// Each company's warehouses, their flat locations, the stock of a product at a location, and
/// the ledger of stock moves. Quantities are in the product's stock unit. Links inside a company
/// use composite keys `(company_id, x_id)`, so nothing can point at another company's location.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("warehouses", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.string("name").length(100);
            table.string("code").length(8);
            table.boolean("active").default(true);
            table.timestamps();

            table.unique(["company_id", "code"]);
            // Target of the locations' composite key.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("locations", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("warehouse_id");
            table.string("name").length(100);
            table.boolean("active").default(true);
            // The company's main location ("WH/Stock"): sales orders default to it.
            table.boolean("is_main").default(false);
            table.timestamps();

            table.index(["warehouse_id"]);
            // Target of the stock levels' and moves' composite keys.
            table.unique(["company_id", "id"]);
            table
                .foreign(["company_id", "warehouse_id"])
                .references("warehouses", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    tx.schema()
        .create("stock_levels", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("product_id").constrained().restrict_on_delete();
            table.foreign_id("location_id");
            table.decimal("quantity", 14, 3).default(0);
            table.decimal("reserved", 14, 3).default(0);
            table.timestamps();

            table.unique(["location_id", "product_id"]);
            table.index(["company_id", "product_id"]);
            table.index(["product_id"]);
            table
                .foreign(["company_id", "location_id"])
                .references("locations", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    tx.schema()
        .create("stock_moves", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("product_id").constrained().restrict_on_delete();
            // A Rust enum stored as text with no check, so later kinds need no table change.
            table.string("kind").length(32);
            // No source: it came into the company's stock. No destination: it left it.
            table.foreign_id("from_location_id").nullable();
            table.foreign_id("to_location_id").nullable();
            table.decimal("quantity", 14, 3);
            table.decimal("unit_cost", 14, 4);
            // The company's average cost and on-hand quantity of the product (all locations)
            // after the move, so the stock value on a past date can be rebuilt.
            table.decimal("average_cost_after", 14, 4);
            table.decimal("quantity_after", 14, 3);
            table.string("reason").length(32).nullable();
            table.text("note").nullable();
            // The document it came from (a receipt, a delivery); empty for manual moves.
            table.string("source_type").length(32).nullable();
            table.big_integer("source_id").nullable();
            table.foreign_id("user_id").nullable().references("users").null_on_delete();
            table.timestamp("created_at");

            table.index(["company_id", "product_id", "id"]);
            table.index(["company_id", "created_at"]);
            table.index(["from_location_id"]);
            table.index(["to_location_id"]);
            table.index(["source_type", "source_id"]);
            table.index(["product_id"]);
            table.index(["user_id"]);
            table
                .foreign(["company_id", "from_location_id"])
                .references("locations", ["company_id", "id"])
                .restrict_on_delete();
            table
                .foreign(["company_id", "to_location_id"])
                .references("locations", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    for statement in [
        "alter table warehouses add constraint warehouses_code_check check (code ~ '^[A-Z0-9]{1,8}$')",
        "create unique index locations_warehouse_name_unique on locations (warehouse_id, lower(name))",
        "create unique index locations_one_main_per_company on locations (company_id) where is_main",
        "alter table locations add constraint locations_main_is_active check (active or not is_main)",
        "alter table stock_levels add constraint stock_quantity_non_negative check (quantity >= 0)",
        "alter table stock_levels add constraint stock_reserved_non_negative check (reserved >= 0)",
        "alter table stock_levels add constraint reserved_lte_quantity check (reserved <= quantity)",
        "alter table stock_moves add constraint quantity_positive check (quantity > 0)",
        "alter table stock_moves add constraint movement_has_direction \
         check (from_location_id is not null or to_location_id is not null)",
        "alter table stock_moves add constraint movement_not_same_location \
         check (from_location_id is null or to_location_id is null or from_location_id <> to_location_id)",
        "alter table stock_moves add constraint stock_moves_costs_non_negative \
         check (unit_cost >= 0 and average_cost_after >= 0 and quantity_after >= 0)",
        "alter table stock_moves add constraint stock_moves_source_pair \
         check ((source_type is null) = (source_id is null))",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

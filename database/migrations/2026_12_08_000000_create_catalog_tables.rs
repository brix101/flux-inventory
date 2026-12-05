use laravel::db::AnyTransaction;

/// The catalog every company shares (units, categories, products) and each company's own
/// settings for a product. The four unit categories and their reference units get fixed ids
/// (`UnitCategory::COUNT`, `Unit::PCS`, ...) so code and factories can name them.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("unit_categories", |table| {
            table.id();
            table.string("name").length(50).unique();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("units", |table| {
            table.id();
            table.foreign_id("unit_category_id").constrained().restrict_on_delete();
            table.string("name").length(50);
            table.decimal("factor", 14, 6);
            table.boolean("is_reference").default(false);
            table.timestamps();

            // Target of the products' composite keys, so a product's units share its category.
            table.unique(["unit_category_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("categories", |table| {
            table.id();
            table
                .foreign_id("parent_id")
                .nullable()
                .references("categories")
                .restrict_on_delete();
            table.string("name").length(100);
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("products", |table| {
            table.id();
            table.string("name");
            table.string("sku").length(64);
            table.string("barcode").length(64).nullable();
            table
                .foreign_id("category_id")
                .nullable()
                .constrained()
                .restrict_on_delete();
            table.string("product_type").length(16);
            table.foreign_id("unit_category_id").constrained().restrict_on_delete();
            table.foreign_id("stock_unit_id");
            table.foreign_id("purchase_unit_id");
            table.text("description").nullable();
            table.boolean("active").default(true);
            // The company it was created in: a label only, changed by a super admin.
            table
                .foreign_id("owner_company_id")
                .references("companies")
                .restrict_on_delete();
            // The shared price per stock unit, in the currency of the company that saved it. It
            // applies only in companies with that currency, never converted.
            table.decimal("sale_price", 14, 4).nullable();
            table.string("price_currency").length(3).nullable();
            table.timestamps();

            table
                .foreign(["unit_category_id", "stock_unit_id"])
                .references("units", ["unit_category_id", "id"])
                .restrict_on_delete();
            table
                .foreign(["unit_category_id", "purchase_unit_id"])
                .references("units", ["unit_category_id", "id"])
                .restrict_on_delete();

            // Target of the company settings' key, so their purchase unit shares the product's category.
            table.unique(["id", "unit_category_id"]);
            table.index(["category_id"]);
            table.index(["stock_unit_id"]);
            table.index(["purchase_unit_id"]);
            table.index(["owner_company_id"]);
        })
        .await?;

    tx.schema()
        .create("company_products", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("product_id").constrained().restrict_on_delete();
            // The product's, copied so the keys below can hold the purchase unit to it.
            table.foreign_id("unit_category_id");
            table.boolean("active").default(true);
            table.decimal("average_cost", 14, 4).default(0);
            table.decimal("sale_price", 14, 4).nullable();
            table.decimal("reorder_level", 14, 3).nullable();
            table.foreign_id("purchase_unit_id").nullable();
            table.timestamps();

            table.unique(["company_id", "product_id"]);
            table.index(["product_id"]);
            table.index(["purchase_unit_id"]);
            table
                .foreign(["product_id", "unit_category_id"])
                .references("products", ["id", "unit_category_id"])
                .restrict_on_delete();
            table
                .foreign(["unit_category_id", "purchase_unit_id"])
                .references("units", ["unit_category_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    for statement in [
        "alter table units add constraint units_factor_check check (factor > 0)",
        "create unique index units_name_unique on units (lower(name))",
        "create unique index units_one_reference_unique on units (unit_category_id) where is_reference",
        "create unique index categories_parent_name_unique on categories (parent_id, lower(name)) nulls not distinct",
        "alter table products add constraint products_product_type_check \
         check (product_type in ('stocked', 'service'))",
        "create unique index products_sku_unique on products (lower(sku))",
        "create unique index products_barcode_unique on products (barcode) where barcode is not null",
        "alter table products add constraint products_sale_price_check \
         check ((sale_price is null or sale_price >= 0) and ((sale_price is null) = (price_currency is null)))",
        "alter table company_products add constraint company_products_numbers_check \
         check (average_cost >= 0 and (sale_price is null or sale_price >= 0) \
         and (reorder_level is null or reorder_level >= 0))",
        "insert into unit_categories (id, name, created_at, updated_at) values \
         (1, 'Count', now(), now()), (2, 'Weight', now(), now()), \
         (3, 'Volume', now(), now()), (4, 'Length', now(), now())",
        "select setval(pg_get_serial_sequence('unit_categories', 'id'), 4)",
        "insert into units (id, unit_category_id, name, factor, is_reference, created_at, updated_at) values \
         (1, 1, 'pcs', 1, true, now(), now()), (2, 2, 'kg', 1, true, now(), now()), \
         (3, 3, 'L', 1, true, now(), now()), (4, 4, 'm', 1, true, now(), now())",
        "select setval(pg_get_serial_sequence('units', 'id'), 4)",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

use laravel::db::AnyTransaction;

/// Pricelists (Sprint 17): shared by every company like products and contacts, each with an
/// owning company (a label), in the creating company's currency for good. Their rules give a
/// product (or every product) a fixed price or a discount from a minimum quantity, optionally
/// between two dates. Each company gives a customer one in `company_partners.pricelist_id`.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("pricelists", |table| {
            table.id();
            // Up to 64 characters.
            table.string("name").length(64);
            // The creating company's, never changed: the rules only apply where it matches.
            table.string("currency").length(3);
            table.boolean("active").default(true);
            // The company it was created in: a label only, changed by a super admin.
            table
                .foreign_id("owner_company_id")
                .references("companies")
                .restrict_on_delete();
            table.timestamps();

            table.index(["owner_company_id"]);
        })
        .await?;

    tx.schema()
        .create("pricelist_items", |table| {
            table.id();
            // Deleting a pricelist: the rules go with it and are not logged one by one; only a
            // pricelist that nothing uses can be deleted.
            table.foreign_id("pricelist_id").constrained().cascade_on_delete();
            // Empty means All products.
            table
                .foreign_id("product_id")
                .nullable()
                .references("products")
                .restrict_on_delete();
            // In the product's stock unit; 0 applies from any quantity.
            table.decimal("min_quantity", 14, 3).default(0);
            table.string("kind").length(16);
            // Per stock unit, in the pricelist's currency (`kind` fixed).
            table.decimal("fixed_price", 14, 4).nullable();
            // A percentage off the price used in the company (`kind` discount).
            table.decimal("discount", 5, 2).nullable();
            // Both inclusive, in the company's own calendar; empty means no limit.
            table.date("valid_from").nullable();
            table.date("valid_to").nullable();
            // The order the rules show in, from 0.
            table.integer("position");
            table.timestamps();

            table.index(["pricelist_id", "position"]);
            table.index(["product_id"]);
        })
        .await?;

    tx.schema()
        .alter("company_partners", |table| {
            // The customer's pricelist in this company: active and in the company's currency,
            // checked on save. A pricelist in use can't be deleted.
            table
                .foreign_id("pricelist_id")
                .nullable()
                .references("pricelists")
                .restrict_on_delete();

            table.index(["pricelist_id"]);
        })
        .await?;

    for statement in [
        "alter table pricelists add constraint pricelists_name_check check (btrim(name) <> '')",
        "alter table pricelists add constraint pricelists_currency_check check (currency ~ '^[A-Z]{3}$')",
        "alter table pricelist_items add constraint pricelist_items_kind_check \
         check (kind in ('fixed', 'discount'))",
        // Exactly one of the price and the discount, the one the kind names.
        "alter table pricelist_items add constraint pricelist_items_price_check \
         check ((kind = 'fixed' and fixed_price is not null and discount is null) \
         or (kind = 'discount' and discount is not null and fixed_price is null))",
        "alter table pricelist_items add constraint pricelist_items_numbers_check \
         check (min_quantity >= 0 and (fixed_price is null or fixed_price >= 0) \
         and (discount is null or discount between 0 and 100) and position >= 0)",
        "alter table pricelist_items add constraint pricelist_items_dates_check \
         check (valid_from is null or valid_to is null or valid_from <= valid_to)",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

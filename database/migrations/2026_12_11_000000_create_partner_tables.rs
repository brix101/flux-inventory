use laravel::db::AnyTransaction;

/// Contacts every company shares (customers and suppliers, like Odoo's partners) and each
/// company's own settings for one: Hide here, payment terms and notes.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("partners", |table| {
            table.id();
            table.string("name");
            // As typed ("123-456-789 000"); clashes are found on letters and digits only.
            table.string("tax_id").length(32).nullable();
            // Stored in lowercase.
            table.string("email").nullable();
            table.string("phone").length(50).nullable();
            table.text("address").nullable();
            table.boolean("is_customer").default(false);
            table.boolean("is_supplier").default(false);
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
        .create("company_partners", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("partner_id").constrained().restrict_on_delete();
            table.boolean("active").default(true);
            // Days after the document date; empty means due at once.
            table.integer("customer_payment_days").nullable();
            table.integer("supplier_payment_days").nullable();
            table.text("notes").nullable();
            table.timestamps();

            table.unique(["company_id", "partner_id"]);
            table.index(["partner_id"]);
        })
        .await?;

    for statement in [
        "alter table partners add constraint partners_role_check check (is_customer or is_supplier)",
        // At least one letter or digit, so no two tax ids made only of punctuation clash.
        "alter table partners add constraint partners_tax_id_check \
         check (tax_id ~ '^[A-Za-z0-9 ./-]*[A-Za-z0-9][A-Za-z0-9 ./-]*$')",
        // The same expressions as `Partner::find_duplicate`. Archived contacts count too.
        "create unique index partners_tax_id_unique on partners \
         (upper(regexp_replace(tax_id, '[^A-Za-z0-9]', '', 'g'))) where tax_id is not null",
        "create unique index partners_email_unique on partners (lower(email)) where email is not null",
        "alter table company_partners add constraint company_partners_payment_days_check \
         check ((customer_payment_days is null or customer_payment_days between 0 and 365) \
         and (supplier_payment_days is null or supplier_payment_days between 0 and 365))",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

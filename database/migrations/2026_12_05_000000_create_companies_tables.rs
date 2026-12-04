use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("companies", |table| {
            table.id();
            table.string("name");
            table.string("code").length(32).unique();
            table.string("currency").length(3);
            table.string("timezone").length(64);
            table.boolean("is_active").default(true);
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("company_user", |table| {
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.boolean("is_default").default(false);
            table.timestamps();

            table.unique(["company_id", "user_id"]);
        })
        .await?;

    tx.schema()
        .create("invitations", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.string("email");
            table.foreign_id("invited_by_id").nullable().references("users").null_on_delete();
            table.timestamp("expires_at");
            table.timestamp("accepted_at").nullable();
            table.timestamps();

            table.index(["company_id", "email"]);
        })
        .await
}

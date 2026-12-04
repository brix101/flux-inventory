use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("groups", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.string("key").length(64).nullable();
            table.string("name").length(100);
            table.string("app").length(32).nullable();
            table.integer("level").default(0);
            table.timestamps();

            table.unique(["company_id", "key"]);
            // Target of the composite keys below, so links can't cross companies.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("group_user", |table| {
            table.foreign_id("company_id");
            table.foreign_id("group_id");
            table.foreign_id("user_id");
            table.timestamps();

            table.unique(["group_id", "user_id"]);
            table.index(["company_id", "user_id"]);
            table
                .foreign(["company_id", "group_id"])
                .references("groups", ["company_id", "id"])
                .cascade_on_delete();
            // Only members of the company can be in its groups; leaving it drops them.
            table
                .foreign(["company_id", "user_id"])
                .references("company_user", ["company_id", "user_id"])
                .cascade_on_delete();
        })
        .await?;

    tx.schema()
        .create("group_implies", |table| {
            table.foreign_id("company_id");
            table.foreign_id("group_id");
            table.foreign_id("implied_group_id");

            table.unique(["group_id", "implied_group_id"]);
            table
                .foreign(["company_id", "group_id"])
                .references("groups", ["company_id", "id"])
                .cascade_on_delete();
            table
                .foreign(["company_id", "implied_group_id"])
                .references("groups", ["company_id", "id"])
                .cascade_on_delete();
        })
        .await?;

    tx.schema()
        .create("group_permissions", |table| {
            table.id();
            table.foreign_id("group_id").constrained().cascade_on_delete();
            table.string("permission").length(64);

            table.unique(["group_id", "permission"]);
        })
        .await?;

    tx.schema()
        .create("permission_overrides", |table| {
            table.id();
            table.foreign_id("company_id");
            table.foreign_id("user_id");
            table.string("permission").length(64);
            table.boolean("granted");
            table.timestamps();

            table.unique(["company_id", "user_id", "permission"]);
            table
                .foreign(["company_id", "user_id"])
                .references("company_user", ["company_id", "user_id"])
                .cascade_on_delete();
        })
        .await
}

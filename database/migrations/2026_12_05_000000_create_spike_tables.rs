use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("spike_companies", |table| {
            table.id();
            table.string("name");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("spike_items", |table| {
            table.id();
            table.foreign_id("spike_company_id").constrained().cascade_on_delete();
            table.string("name");
            table.big_integer("qty");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("spike_audits", |table| {
            table.id();
            table.big_integer("company_id").nullable();
            table.string("entity");
            table.big_integer("entity_id");
            table.jsonb("changes");
            table.timestamps();
        })
        .await
}

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("document_sequences", |table| {
            table.id();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            table.string("code").length(16);
            table.integer("year");
            table.big_integer("next_number").default(1);
            table.timestamps();

            table.unique(["company_id", "code", "year"]);
        })
        .await
}

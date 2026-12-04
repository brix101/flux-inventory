use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // No foreign keys: deleting a user or a company must never touch the log.
    tx.schema()
        .create("audit_logs", |table| {
            table.id();
            table.big_integer("company_id").nullable();
            table.big_integer("user_id").nullable();
            table.string("user_name");
            table.string("event").length(64);
            table.string("record_type").length(64);
            table.big_integer("record_id");
            table.string("record_label");
            table.string("subject_type").length(64);
            table.big_integer("subject_id");
            table.jsonb("changes");
            table.string("request_id").length(128).nullable();
            table.ip_address("ip").nullable();
            table.timestamp("created_at").use_current();

            table.index(["company_id", "id"]);
            table.index(["subject_type", "subject_id", "id"]);
        })
        .await?;

    // The log is append-only, whatever database user runs the statement.
    tx.query(
        "CREATE OR REPLACE FUNCTION audit_logs_append_only() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN RAISE EXCEPTION 'audit_logs is append-only'; END; $$",
    )
    .statement()
    .await?;
    tx.query(
        "CREATE TRIGGER audit_logs_no_change BEFORE UPDATE OR DELETE ON audit_logs \
         FOR EACH ROW EXECUTE FUNCTION audit_logs_append_only()",
    )
    .statement()
    .await?;
    tx.query(
        "CREATE TRIGGER audit_logs_no_truncate BEFORE TRUNCATE ON audit_logs \
         FOR EACH STATEMENT EXECUTE FUNCTION audit_logs_append_only()",
    )
    .statement()
    .await?;

    Ok(())
}

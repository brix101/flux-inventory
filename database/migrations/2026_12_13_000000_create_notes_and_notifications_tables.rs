use laravel::db::AnyTransaction;

/// Notes on a record (Odoo's "Log note"), each company's own even on a shared product or contact,
/// and the notifications they send: a mention, Ask to check, later approvals. Neither is audited.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("notes", |table| {
            table.id();
            // Notes are never deleted, so neither is a company that has some.
            table.foreign_id("company_id").constrained().restrict_on_delete();
            // A key of `records::RecordType` ("product", "partner"); no foreign key, like the
            // audit log.
            table.string("record_type").length(64);
            table.big_integer("record_id");
            // `note` or `check_request`.
            table.string("kind").length(32);
            // Plain text: a note's text, or a check request's message (may be empty).
            table.text("body");
            // `[{id, name}]`: who the note mentions, or the person asked to check.
            table.jsonb("mentions").default("[]");
            // No foreign key: deleting a user must never touch a posted note.
            table.big_integer("user_id").nullable();
            table.string("user_name");
            table.timestamp("created_at");

            table.index(["company_id", "record_type", "record_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("notifications", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.foreign_id("company_id").constrained().cascade_on_delete();
            // `mentioned`, `check_requested`; approvals and low stock later.
            table.string("kind").length(32);
            table.big_integer("actor_id").nullable();
            table.string("actor_name");
            table.string("record_type").length(64);
            table.big_integer("record_id");
            // Excerpt, message, number, amount (a string), reason: whichever the kind uses.
            table.jsonb("data").default("{}");
            table.timestamp("read_at").nullable();
            table.timestamp("created_at");

            table.index(["user_id", "id"]);
            table.index(["created_at"]);
        })
        .await?;

    for statement in [
        "alter table notes add constraint notes_kind_check check (kind in ('note', 'check_request'))",
        "create index notifications_unread_index on notifications (user_id) where read_at is null",
        "alter table notifications add constraint notifications_kind_check \
         check (kind in ('mentioned', 'check_requested'))",
        // A posted note can't be changed or removed by the app. The table's owner (or a superuser)
        // can still disable triggers; from Sprint 18 the app runs as a role that owns nothing.
        "create or replace function notes_unchangeable() returns trigger language plpgsql as $$ \
         begin raise exception 'a posted note can''t be changed or deleted'; end; $$",
        "create trigger notes_no_change before update or delete on notes \
         for each row execute function notes_unchangeable()",
        // A row trigger never sees TRUNCATE.
        "create trigger notes_no_truncate before truncate on notes \
         for each statement execute function notes_unchangeable()",
        // Notes can't go, so notes in any company keep their product or contact from being
        // deleted, like a foreign key would (decided 2026-12-10). Archive stays available.
        "create or replace function keep_noted_record() returns trigger language plpgsql as $$ \
         begin \
         if exists (select 1 from notes where record_type = tg_argv[0] and record_id = old.id) then \
         raise exception 'this % has notes; archive it instead', tg_argv[1] using errcode = '23503'; \
         end if; \
         return old; \
         end; $$",
        "create trigger products_keep_noted before delete on products \
         for each row execute function keep_noted_record('product', 'product')",
        "create trigger partners_keep_noted before delete on partners \
         for each row execute function keep_noted_record('partner', 'contact')",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}

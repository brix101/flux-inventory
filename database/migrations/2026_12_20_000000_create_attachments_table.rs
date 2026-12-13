use laravel::db::AnyTransaction;

/// Attachments (Sprint 16): files on a record in one company, each normally posted with a note.
/// The files live under `companies/{company_id}/attachments/{folder}/` on the private disk; the row
/// is never deleted, so a removed or deleted file still shows in its note.
///
/// The note is held to the same company through the composite key `(company_id, note_id)`, which
/// needs the new unique index on `notes(company_id, id)`.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("notes", |table| {
            // Target of the attachments' composite key.
            table.unique(["company_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("attachments", |table| {
            table.id();
            // Rows stay with their notes, which are never deleted.
            table.foreign_id("company_id").constrained().restrict_on_delete();
            // A key of `records::RecordType`; no foreign key, like notes and the audit log.
            table.string("record_type").length(64);
            table.big_integer("record_id");
            // The note it came with; empty for a file posted without one (Sprint 18's payments).
            table.foreign_id("note_id").nullable();
            // The name the uploader's file had, cleaned: never a path.
            table.string("original_name").length(200);
            // `image` or `pdf`, with the content type and extension read from the content.
            table.string("kind").length(16);
            table.string("content_type").length(64);
            table.string("extension").length(8);
            // In bytes.
            table.big_integer("size");
            // The folder under `companies/{company_id}/attachments/`.
            table.uuid("folder");
            // `processing`, `ready` or `failed`.
            table.string("status").length(16).default("processing");
            table
                .foreign_id("uploaded_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("uploaded_at");
            // Remove: hidden but kept.
            table
                .foreign_id("removed_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("removed_at").nullable();
            // Delete for good (super admins, on a removed file): the files go, the row stays.
            table
                .foreign_id("deleted_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamp("deleted_at").nullable();
            table.timestamps();

            table.unique(["folder"]);
            table.index(["company_id", "record_type", "record_id"]);
            table.index(["company_id", "note_id"]);
            table.index(["uploaded_by"]);
            table.index(["removed_by"]);
            table.index(["deleted_by"]);
            table
                .foreign(["company_id", "note_id"])
                .references("notes", ["company_id", "id"])
                .restrict_on_delete();
        })
        .await?;

    for statement in [
        "alter table attachments add constraint attachments_type_check check ( \
         (kind, content_type, extension) in ( \
         ('image', 'image/jpeg', 'jpg'), ('image', 'image/png', 'png'), \
         ('image', 'image/webp', 'webp'), ('pdf', 'application/pdf', 'pdf')))",
        "alter table attachments add constraint attachments_status_check \
         check (status in ('processing', 'ready', 'failed'))",
        "alter table attachments add constraint attachments_name_check \
         check (btrim(original_name) <> '')",
        "alter table attachments add constraint attachments_size_check check (size > 0)",
        "alter table attachments add constraint attachments_removed_check \
         check (removed_by is null or removed_at is not null)",
        // Only a removed file is deleted for good.
        "alter table attachments add constraint attachments_deleted_check \
         check ((deleted_at is null or removed_at is not null) \
         and (deleted_by is null or deleted_at is not null))",
    ] {
        tx.query(statement).statement().await?;
    }
    Ok(())
}

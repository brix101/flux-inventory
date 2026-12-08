use laravel::auth::Authenticated;
use laravel::http::Download;
use laravel::prelude::*;
use laravel::task;

use crate::access::Permission;
use crate::audit::{self, FieldChange};
use crate::export::{self, Cell, Column, Kind, MAX_ROWS, Sheet};
use crate::http::handlers::settings::audit_logs::{self, AuditFilters, Visible, other_companies};
use crate::models::{Company, CompanyPolicy, User};

/// Admin → Audit log as `.xlsx`: the page's entries with its filters, newest first, across every
/// page.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<AuditFilters>,
    request: Request,
) -> laravel::Result<Download> {
    export::ensure_from_export_button(&request)?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::AuditView))
        .await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::DataExport))
        .await?;

    let sheet = sheet(&company, &filters, Visible::to(&user, &company).await?).await?;
    let rows = sheet.rows.len();
    let timezone = export::timezone(&company);
    let bytes = task::spawn_blocking(move || export::workbook(&sheet, &timezone)).await??;
    export::log(
        &company,
        "Audit log",
        &audit_logs::describe(&company, &filters).await?,
        rows,
    )
    .await?;

    Ok(export::download("audit-log", &company, bytes))
}

/// The export's sheet: When (in the company's timezone, named in the header), User, Event, Record
/// type, Record, Changes and the other company an entry was made in. Refuses more than
/// [`MAX_ROWS`] entries. What `visible` leaves out (average costs, stock moves, contacts the
/// viewer may not see) is left out, as on the page.
pub async fn sheet(company: &Company, filters: &AuditFilters, visible: Visible) -> laravel::Result<Sheet> {
    let logs = audit_logs::query(company, filters, visible)
        .limit(MAX_ROWS as u64 + 1)
        .get()
        .await?;
    export::too_many(logs.len())?;
    let made_in = other_companies(company, &logs).await?;

    let rows = logs
        .into_iter()
        .map(|log| {
            let log = audit_logs::visible_changes(log, visible.cost);
            vec![
                Cell::DateTime(log.created_at),
                Cell::Text(log.user_name),
                Cell::Text(audit::event_label(&log.event).to_owned()),
                Cell::Text(audit::record_type_label(&log.record_type).to_owned()),
                Cell::Text(log.record_label),
                Cell::Text(changes(&log.changes.0)),
                Cell::text(log.company_id.and_then(|id| made_in.get(&id).cloned())),
            ]
        })
        .collect();

    Ok(Sheet {
        name: "Audit log".to_owned(),
        columns: vec![
            Column::new(format!("When ({})", company.timezone), Kind::DateTime),
            Column::new("User", Kind::Text),
            Column::new("Event", Kind::Text),
            Column::new("Record type", Kind::Text),
            Column::new("Record", Kind::Text),
            Column::new("Changes", Kind::Text),
            Column::new("Made in", Kind::Text),
        ],
        rows,
    })
}

/// `Field: old → new; …` as the History panel shows it: a field set for the first time reads
/// `Field: new`, and a cleared one `Field: old → —`.
fn changes(changes: &[FieldChange]) -> String {
    changes
        .iter()
        .map(|change| {
            let new = change.new.as_deref().unwrap_or("—");
            match &change.old {
                Some(old) => format!("{}: {old} → {new}", change.field),
                None => format!("{}: {new}", change.field),
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(field: &str, old: Option<&str>, new: Option<&str>) -> FieldChange {
        FieldChange {
            field: field.to_owned(),
            old: old.map(str::to_owned),
            new: new.map(str::to_owned),
        }
    }

    #[test]
    fn changes_read_like_the_history_panel() {
        let line = changes(&[
            change("Name", Some("Bolt"), Some("Hex bolt")),
            change("Barcode", None, Some("123")),
            change("Category", Some("Hardware"), None),
        ]);

        assert_eq!(line, "Name: Bolt → Hex bolt; Barcode: 123; Category: Hardware → —");
        assert_eq!(changes(&[]), "");
    }
}

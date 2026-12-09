use laravel::auth::Authenticated;
use laravel::prelude::*;
use serde::Serialize;

use crate::models::{Company, User};
use crate::records::{self, Target};

#[laravel::query]
pub struct RecordViewersQuery {
    r#type: Option<String>,
    id: Option<i64>,
}

/// A person the `@` and Ask to check pickers offer.
#[derive(Serialize)]
pub struct RecordViewer {
    id: i64,
    name: String,
}

/// This company's members who can view the record (`?type=product&id=12`), by name: who a note
/// may mention and who may be asked to check it. 404 for an unknown type or id, 403 for a user
/// who may not view the record. Never cached: access changes.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(query): Query<RecordViewersQuery>,
) -> laravel::Result<Response> {
    let (Some(record_type), Some(id)) = (query.r#type, query.id) else {
        return Err(laravel::abort(404));
    };
    let target = Target::find_or_404(&record_type, id).await?;
    target.ensure_can_view(&user, &company).await?;

    let viewers: Vec<RecordViewer> = records::viewers(&company, &target)
        .await?
        .into_iter()
        .map(|viewer| RecordViewer {
            id: viewer.id,
            name: viewer.name,
        })
        .collect();

    Ok(Json(viewers).with_header("cache-control", "private, no-store"))
}

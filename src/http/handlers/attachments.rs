//! Uploading files with a note (`POST /{company}/attachments`): the record named by type and id,
//! the note's text and mentions, and up to 10 files, through [`attachments::store`]. Text-only
//! notes go to `POST /{company}/notes`, which needs only the record's view permission.

use laravel::auth::Authenticated;
use laravel::http::{Next, UploadedFile, middleware};
use laravel::prelude::*;
use laravel::validation::ValidatesRequest;
use serde_json::Value;

use crate::access::{self, Permission};
use crate::attachments;
use crate::models::{Company, User};
use crate::records::Target;

/// The edit permissions that let someone attach files to some record ([`Target::can_attach`]).
const ATTACHING: [Permission; 5] = [
    Permission::ProductsEdit,
    Permission::CustomersEdit,
    Permission::SuppliersEdit,
    Permission::PurchaseOrdersEdit,
    Permission::RequisitionsEdit,
];

/// The upload route's first check: a member who may attach files to nothing in this company is
/// refused (403) before the body is read, so a large upload never writes its files to disk. It
/// reads only the user's grants (loaded once per request); the record's own check comes once the
/// body names it. Super admins pass.
#[middleware]
pub async fn ensure_can_attach_here(
    user: Authenticated<User>,
    company: Company,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    let mut allowed = user.is_super_admin;
    for permission in ATTACHING {
        if allowed {
            break;
        }
        allowed = access::allows(&user, &company, permission).await?;
    }
    laravel::abort_unless(allowed, 403)?;
    Ok(next.run(request).await)
}

/// The files carry no rules here: [`attachments::store`] checks their number, type (by content),
/// size and pixels after the permission check, so the note's and the files' errors come back in
/// one 422 (`files.{index}`), which per-field rules would split across two answers. The form
/// shares the note box's error bag (`note`).
#[laravel::input]
#[validate(form = "note")]
pub struct AttachmentForm {
    #[validate(required, max_length(50), label = "record type")]
    record_type: String,
    #[validate(required, label = "record")]
    record_id: i64,
    body: Option<String>,
    #[validate(max_items(100))]
    mentions: Option<Vec<i64>>,
    #[serde(default)]
    files: Vec<UploadedFile>,
}

/// The record as the body names it, read before any rule runs.
#[laravel::input]
struct NamedRecord {
    record_type: Option<Value>,
    record_id: Option<Value>,
}

/// Someone who may not attach files to the record is refused (403, or 404 for an unknown record or
/// another company's document) before any field or file is checked, so the errors never tell them
/// which files would pass. A body that doesn't name a record gets the rules' field errors.
impl ValidatesRequest for AttachmentForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        let Ok(named) = request.parse::<NamedRecord>() else {
            return Ok(true);
        };
        let (Some(record_type), Some(record_id)) = (
            named.record_type.as_ref().and_then(Value::as_str),
            named.record_id.as_ref().and_then(as_id),
        ) else {
            return Ok(true);
        };
        let target = Target::find_or_404(record_type, record_id).await?;
        target.ensure_can_attach(&user, &company).await?;
        Ok(true)
    }
}

/// An id sent as a JSON number or as form text.
fn as_id(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

/// The page reloads only its notes.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<AttachmentForm>,
) -> laravel::Result<Redirect> {
    let target = Target::find_or_404(&form.record_type, form.record_id).await?;
    attachments::store(
        &user,
        &company,
        &target,
        form.body.as_deref().unwrap_or_default(),
        form.mentions.as_deref().unwrap_or_default(),
        form.files,
    )
    .await?;

    Ok(Redirect::back())
}

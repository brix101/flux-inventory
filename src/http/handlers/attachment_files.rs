//! Delete for good (`DELETE /{company}/attachments/{attachment}/file`): super admins only, on a
//! removed file; deletes its files and keeps the row, through `attachments::delete_files`.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::attachments;
use crate::models::{Attachment, Company, User};

/// The attachment comes through the company's scoped binding: another company's is 404. A file
/// not removed yet, or already deleted, is refused as an error toast back on the page (the note
/// box has no field to show it next to); a JSON client gets the 422.
pub async fn destroy(
    user: Authenticated<User>,
    company: Company,
    attachment: Attachment,
    request: Request,
) -> laravel::Result<Redirect> {
    match attachments::delete_files(&user, &company, &attachment).await {
        Ok(deleted) => inertia::flash("toast", format!("{} deleted for good.", deleted.original_name))?,
        Err(error) => match refusal(&error) {
            Some(message) if !request.expects_json() => inertia::flash("error", message)?,
            _ => return Err(error),
        },
    }
    Ok(Redirect::back())
}

/// The message of a validation refusal.
fn refusal(error: &laravel::Error) -> Option<String> {
    let invalid = error.downcast_ref::<InvalidInput>()?;
    invalid.errors().values().flatten().next().cloned()
}

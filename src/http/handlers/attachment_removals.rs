//! Remove (`POST /{company}/attachments/{attachment}/removal`): hides the file and keeps it, with
//! the record's edit permission, through `attachments::remove`.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;

use crate::attachments;
use crate::models::{Attachment, Company, User};

/// The attachment comes through the company's scoped binding: another company's is 404.
pub async fn store(user: Authenticated<User>, company: Company, attachment: Attachment) -> laravel::Result<Redirect> {
    let removed = attachments::remove(&user, &company, &attachment).await?;
    inertia::flash("toast", format!("{} removed.", removed.original_name))?;
    Ok(Redirect::back())
}

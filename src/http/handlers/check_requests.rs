//! Ask to check (`store`): asks one of the record's viewers in this company to look at it, as a
//! `check_request` note in its timeline and a notification for them ([`notes::request_check`]).

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::prelude::*;

use crate::models::{Company, User};
use crate::notes;
use crate::records::Target;

/// The record by type key and id, the person asked and an optional message. The message's length
/// is checked in characters by [`notes::request_check`]. Its own form name keeps its errors apart
/// from the record page's forms.
#[laravel::input]
#[validate(authenticated, form = "check_request")]
pub struct CheckRequestForm {
    #[validate(required, max_length(50), label = "record type")]
    r#type: String,
    #[validate(required, label = "record")]
    id: i64,
    #[validate(required, label = "person")]
    user_id: i64,
    message: Option<String>,
}

/// 404 for an unknown record, 403 for someone who may not view it; asking yourself, someone who
/// can't view it here or a message over 500 characters comes back as a field error.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<CheckRequestForm>,
) -> laravel::Result<Redirect> {
    let target = Target::find_or_404(&form.r#type, form.id).await?;
    let note = notes::request_check(
        &user,
        &company,
        &target,
        form.user_id,
        form.message.as_deref().unwrap_or_default(),
    )
    .await?;

    // A check request's one mention is the person asked.
    let person = &note.mentions.0[0].name;
    inertia::flash("toast", format!("Asked {person} to check {}.", target.label()))?;
    Ok(Redirect::back())
}

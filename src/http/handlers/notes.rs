//! Log note (`store`): a note on a record in this company, from its History panel, mentioning some
//! of the record's viewers here ([`notes::post`]). Notes are never edited or deleted, so there is
//! nothing else.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Company, User};
use crate::notes;
use crate::records::Target;

/// The record by type key and id, the text and the ids of the people it mentions. The text's
/// length (in characters), blank text and who may be mentioned are checked by [`notes::post`]; the
/// list's cap only stops a huge list before it is looked at. Its own form name keeps its errors
/// apart from the record page's forms.
#[laravel::input]
#[validate(authenticated, form = "note")]
pub struct NoteForm {
    #[validate(required, max_length(50), label = "record type")]
    r#type: String,
    #[validate(required, label = "record")]
    id: i64,
    body: Option<String>,
    #[validate(max_items(100))]
    mentions: Option<Vec<i64>>,
}

/// 404 for an unknown record, 403 for someone who may not view it; an empty or too long note and a
/// mention of anyone who can't view the record here come back as field errors. The page reloads
/// only its notes.
pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<NoteForm>,
) -> laravel::Result<Redirect> {
    let target = Target::find_or_404(&form.r#type, form.id).await?;
    notes::post(
        &user,
        &company,
        &target,
        form.body.as_deref().unwrap_or_default(),
        form.mentions.as_deref().unwrap_or_default(),
    )
    .await?;

    Ok(Redirect::back())
}
